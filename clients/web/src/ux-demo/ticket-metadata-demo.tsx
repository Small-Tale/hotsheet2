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
import { AttachmentGallery, attachmentGalleryZoomModel } from '../components/attachment-gallery';
import {
  type AttachmentGalleryControlBindings,
  wireAttachmentGalleryControls,
  wireGalleryVolumeSurface,
} from '../components/attachment-gallery-interactions';
import { BulkTicketDialog } from '../components/bulk-ticket-dialog';
import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { GalleryVolumePanel } from '../components/gallery-volume-panel';
import { type TicketAttachmentItem, TicketAttachments } from '../components/ticket-attachments';
import { wireTicketAttachmentActions } from '../components/ticket-attachments-interactions';
import { TicketBlockers } from '../components/ticket-blockers';
import { TicketCategorySelect } from '../components/ticket-category-select';
import { TicketCodeReview } from '../components/ticket-code-review';
import { TicketInfoPanel } from '../components/ticket-info-panel';
import { TicketPrioritySelect } from '../components/ticket-priority-select';
import { TicketStatusMenu } from '../components/ticket-status-menu';
import { TicketTimeline } from '../components/ticket-timeline';
import type { MenuTrigger, TriggeredMenuState } from '../context-menu-position';
import { ticketDraftKey } from '../ticket-draft-store';
import { timelineMilestoneDemoFields, timelineScheduleDemo } from './bulk-ticket-dialog-demo';
import { selectedId } from './components/demo-state';
import { readerAttachments, readerFeedbackChoiceSelections, SIDEBAR_FEEDBACK_DETAILS } from './content-components-demo';
import { DEMO_ACTIONS, DEMO_MARKERS } from './demo-actions';
import type { DemoModule } from './demo-module';
import { listen } from './demo-module';
import { recordCollectionEvent } from './ticket-collections-demo';

export function TicketCategorySelectDemo() {
  return (
    <CatalogExample label="Interactive" viewport={{ width: 'control' }}>
      <TicketCategorySelect name="demo-category" value="feature" />
    </CatalogExample>
  );
}
export function TicketPrioritySelectDemo() {
  return (
    <CatalogExample label="Interactive" viewport={{ width: 'control' }}>
      <TicketPrioritySelect name="demo-priority" value="urgent" />
    </CatalogExample>
  );
}
export function TicketStatusMenuDemo() {
  return (
    <>
      <CatalogExample align="glyph" label="Status" rootAttributes={{ 'data-status-menu-demo': '' }}>
        <TicketStatusMenu
          value={statusMenuDemoStatus.value}
          startedPhase={statusMenuDemoStartedPhase.value || undefined}
          canEditStartedPhase
        />
      </CatalogExample>
      <CatalogExample align="glyph" label="Read-Only Provider">
        <TicketStatusMenu value="started" startedPhase="final_testing" disabled />
      </CatalogExample>
    </>
  );
}
export const statusMenuDemoStatus = signal<
  'not_started' | 'started' | 'completed' | 'verified' | 'backlog' | 'archive'
>('started');
export const statusMenuDemoStartedPhase = signal<StartedPhase | ''>('planning');
export function TicketInfoPanelDemo() {
  return (
    <>
      <CatalogExample
        label="Loaded"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketInfoPanel
          status="started"
          priority="high"
          category="feature"
          tags={['client', 'ux']}
          details={
            '## Implementation notes\n\nBuild the reusable metadata and details presentation independently from the inspector shell.'
          }
          blockedReason="Waiting for final design review."
          notes={[
            {
              id: 'review',
              kind: 'regular',
              author: 'Claude',
              time: '10 minutes ago',
              body: 'The metadata and notes now share the inspector’s controlled state.',
            },
          ]}
          providerName="Hot Sheet Git"
          updatedLabel="Updated 2 minutes ago"
        />
      </CatalogExample>
      <CatalogExample
        label="Sidebar Description Feedback Choices (HS2-0MET3B)"
        note="A description marked FEEDBACK NEEDED: selectable groups inside the click-to-edit Details surface."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketInfoPanel
          status="started"
          priority="default"
          category="task"
          tags={[]}
          details={SIDEBAR_FEEDBACK_DETAILS}
          feedbackNeeded
          feedbackChoiceSelections={readerFeedbackChoiceSelections.value}
          providerName="Hot Sheet Git"
          updatedLabel="Updated 5 minutes ago"
        />
      </CatalogExample>
      <CatalogExample
        label="Placeholder"
        note="The value-free loading state the inspector skeleton composes."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketInfoPanel placeholder />
      </CatalogExample>
    </>
  );
}
export function TicketTimelineDemo() {
  return (
    <>
      <CatalogExample
        label="Interactive"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketTimeline milestoneFields={timelineMilestoneDemoFields()} />
        <BulkTicketDialog state={timelineScheduleDemo.value} />
      </CatalogExample>
      <CatalogExample
        label="With AI Usage"
        note="Elapsed time follows the time column; tokens and models align with each step name. Usage by model and in total sits under the rail (HS2-ZA7W6E, HS2-J14225, HS2-XQTCBA)."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketTimeline
          usage={[
            { label: 'opus', value: '176K tokens · ≈$1.52' },
            { label: 'sonnet', value: '38K tokens · ≈$0.32' },
            { label: 'Total', value: '214K tokens · ≈$1.84' },
          ]}
          entries={[
            { id: 'created', time: '2h ago', title: 'Ticket created', durationToNext: '48m', emphasized: true },
            {
              id: 'analyzing',
              time: '1h ago',
              title: 'Analyzing',
              durationToNext: '12m',
              usageToNext: '38K tokens · opus',
              emphasized: true,
            },
            {
              id: 'working',
              time: '58m ago',
              title: 'Working',
              durationToNext: '41m',
              usageToNext: '162K tokens · opus, sonnet',
              emphasized: true,
            },
            {
              id: 'testing',
              time: '17m ago',
              title: 'Initial testing',
              usageToNext: '14K tokens · sonnet',
              emphasized: true,
            },
          ]}
        />
      </CatalogExample>
      <CatalogExample
        label="Work Under Way"
        note="While a worker holds the ticket, the last stage shows a spinner and its time left; each step's bar is its share of the estimated total (HS2-ST6RN1, HS2-TE86WX)."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketTimeline
          entries={[
            {
              id: 'created',
              time: '45m ago',
              title: 'Ticket created',
              durationToNext: '5m',
              emphasized: true,
              share: { start: 0, size: 5 / 60 },
            },
            {
              id: 'analyzing',
              time: '40m ago',
              title: 'Analyzing',
              durationToNext: '30m',
              emphasized: true,
              share: { start: 5 / 60, size: 30 / 60 },
            },
            {
              id: 'working',
              time: '10m ago',
              title: 'Working',
              emphasized: true,
              inProgress: { label: '~15m left', title: 'This phase typically takes about 25m' },
              share: { start: 35 / 60, size: 10 / 60, estimate: 15 / 60 },
            },
          ]}
        />
      </CatalogExample>
    </>
  );
}
const demoImages = [
  {
    id: 'wide',
    name: 'wide-layout.svg',
    url: '/ux-gallery-preview.svg',
    annotationCount: 2,
    round: 1,
    batch_id: 'problem',
    actor: { display_name: 'Brian', role: 'human' as const },
    purpose: 'problem_evidence' as const,
  },
  {
    id: 'narrow',
    name: 'narrow-layout.svg',
    url: '/ux-gallery-preview.svg?variant=narrow',
    round: 1,
    batch_id: 'problem',
    actor: { display_name: 'Brian', role: 'human' as const },
    purpose: 'problem_evidence' as const,
  },
  {
    id: 'video',
    name: 'walkthrough.mp4',
    url: '/ux-gallery-video.mp4',
    thumbnailUrl: '/ux-gallery-preview.svg?variant=video',
    annotationCount: 1,
    batch_id: 'fix',
    batch_label: 'Corrected implementation',
    actor: { identity: 'codex', role: 'ai' as const },
    purpose: 'correctness_evidence' as const,
  },
];
export const galleryDemoUrl = signal<string | undefined>(demoImages[0].url);
export const galleryDemoScale = signal<number | undefined>(undefined);
export const galleryDemoMarkup = signal(false),
  galleryDemoDrawMode = signal(false),
  galleryDemoSelectedAnnotation = signal<string | undefined>('demo-annotation'),
  galleryDemoPlayhead = signal(1500),
  galleryDemoPlaying = signal(false),
  galleryDemoVolume = signal(1),
  galleryDemoMuted = signal(false),
  galleryDemoVolumeOpen = signal(false);
const imageAnnotations = [
  { id: 'demo-annotation', x: 900, y: 1100, width: 3000, height: 2400, text: 'Review this alignment' },
];
const shapeShowcaseAnnotations: MediaAnnotation[] = [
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
function galleryDemoGeometry() {
  const width = typeof window === 'undefined' ? 1140 : window.innerWidth,
    height = typeof window === 'undefined' ? 820 : window.innerHeight;
  return {
    naturalWidth: 1600,
    naturalHeight: 1000,
    availableWidth: Math.max(320, width - 40),
    availableHeight: Math.max(240, height - 220),
  };
}
export function setGalleryDemo(open: boolean) {
  galleryDemoUrl.value = open ? demoImages[0].url : undefined;
  galleryDemoScale.value = undefined;
  galleryDemoMarkup.value = false;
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
  galleryDemoUrl.value = demoImages[(Math.max(0, index) + delta + demoImages.length) % demoImages.length].url;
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
  { ...demoImages[0], id: 'gh-shot', annotationCount: 0, batch_id: 'gh', batch_label: 'Repro' },
];
/** A delete-only provider's rows (Jira, HS2-51ADSG): read-only links whose menu offers only Remove-class actions. */
const deleteOnlyAttachmentDemoItems: TicketAttachmentItem[] = [
  { id: 'jira-log', name: 'server.log', url: 'data:text/plain,server', batch_id: 'jira', batch_label: 'Evidence' },
  { ...demoImages[0], id: 'jira-shot', annotationCount: 0, batch_id: 'jira', batch_label: 'Evidence' },
];
/** Distinct items for the remote-device specimen, so its rows never collide with the editable example (HS2-NWWF1Z). */
const remoteAttachmentDemoItems: TicketAttachmentItem[] = [
  { id: 'remote-notes', name: 'notes.txt', url: 'data:text/plain,notes', batch_id: 'remote', batch_label: 'Evidence' },
  { ...demoImages[0], id: 'remote-shot', batch_id: 'remote', batch_label: 'Evidence' },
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
export function AttachmentGalleryDemo() {
  const galleryMenu = attachmentDemoMenu.value,
    video = galleryDemoUrl.value === demoImages[2].url,
    animatedSvg = galleryDemoUrl.value === demoImages[1].url,
    timed = video || animatedSvg,
    showcase = typeof window !== 'undefined' && new URLSearchParams(window.location.search).has('annotation-shapes'),
    annotations = showcase
      ? shapeShowcaseAnnotations.map((annotation) =>
          timed ? { ...annotation, start_ms: 1000, end_ms: 3000 } : annotation,
        )
      : timed
        ? galleryDemoVideoAnnotations.value
        : imageAnnotations;
  return (
    <CatalogExample
      align={galleryDemoUrl.value ? undefined : 'inline-control'}
      label="Interactive"
      note="The gallery is a full-screen overlay; closing it leaves a control that reopens it."
    >
      {galleryDemoUrl.value ? (
        <AttachmentGallery
          images={demoImages}
          activeUrl={galleryDemoUrl.value}
          geometry={galleryDemoGeometry()}
          selectedScale={galleryDemoScale.value}
          annotations={annotations}
          markup={galleryDemoMarkup.value}
          drawMode={galleryDemoDrawMode.value}
          selectedAnnotation={showcase ? 'insert' : galleryDemoSelectedAnnotation.value}
          playheadMs={timed ? galleryDemoPlayhead.value : 0}
          durationMs={video ? 6000 : animatedSvg ? 4000 : 0}
          playing={galleryDemoPlaying.value}
          volume={galleryDemoVolume.value}
          muted={galleryDemoMuted.value}
          volumeOpen={galleryDemoVolumeOpen.value}
        />
      ) : (
        <button type="button" data-action="open-gallery-demo">
          Open Gallery
        </button>
      )}
      {galleryMenu?.origin === 'gallery' && (
        <AttachmentContextMenu x={galleryMenu.x} y={galleryMenu.y} kind={galleryMenu.kind} />
      )}
    </CatalogExample>
  );
}
/** The Info tab's Blocked By section: open, done, and unavailable blockers, an empty section, and an unsupported source (HS2-CHH28E). */
export function TicketBlockersDemo() {
  const viewport = { width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true } as const;
  return (
    <>
      <CatalogExample label="Blockers" viewport={viewport}>
        <TicketBlockers
          slug="HS2-29MDFH"
          availability={{ enabled: true }}
          rows={[
            {
              nativeId: 'open',
              reference: '@hotsheet2/hs2-git:open',
              slug: 'HS2-8WG3W9',
              title: 'Measure render cost after the stability fix',
              state: 'open',
            },
            {
              nativeId: 'done',
              reference: '@hotsheet2/hs2-git:done',
              slug: 'HS2-4QK2PA',
              title: 'Land the shared list virtualization',
              state: 'done',
            },
            { nativeId: '01JZZZZZZZZZZZZZZZZZZZZZZZ', reference: '@hotsheet2/hs2-git:missing', state: 'unavailable' },
          ]}
        />
      </CatalogExample>
      <CatalogExample label="Removing" viewport={viewport}>
        <TicketBlockers
          slug="HS2-29MDFH"
          availability={{ enabled: true }}
          removing={['open']}
          rows={[
            {
              nativeId: 'open',
              reference: '@hotsheet2/hs2-git:open',
              slug: 'HS2-8WG3W9',
              title: 'Measure render cost after the stability fix',
              state: 'open',
            },
          ]}
        />
      </CatalogExample>
      <CatalogExample label="No Blockers" viewport={viewport}>
        <TicketBlockers slug="HS2-29MDFH" availability={{ enabled: true }} rows={[]} />
      </CatalogExample>
      <CatalogExample label="Unsupported Source" viewport={viewport}>
        <TicketBlockers
          slug="GH-42"
          availability={{
            enabled: false,
            disabledReason: 'GitHub Issues tickets cannot record blocking dependencies.',
          }}
          rows={[]}
        />
      </CatalogExample>
    </>
  );
}
export function TicketCodeReviewDemo() {
  return (
    <>
      <CatalogExample
        label="Configured — Disjoint Bundles"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview
          review={{
            difftool: 'Glassbox',
            truncated: false,
            summary: {
              files: { total: 9, docs: 2, tests: 3, source: 3, other: 1 },
              tests_added: 2,
              tests_modified: 1,
            },
            ranges: [
              { from: 'aaa1111', to: 'bbb2222', count: 2 },
              { from: 'ccc3333', to: 'ddd4444', count: 2 },
            ],
            commits: [
              {
                sha: 'eee5555',
                short_sha: 'eee5555',
                subject: 'HS2-DEMO: follow-up still in a worktree',
                committed_at: '2026-09-02T11:00:00Z',
                unmerged: { branch: 'worktree-review-follow-up', worktree: '/repo/.worktrees/review-follow-up' },
              },
              {
                sha: 'ddd4444',
                short_sha: 'ddd4444',
                subject: 'HS2-DEMO: complete the later review bundle',
                committed_at: '2026-09-02T10:00:00Z',
              },
              {
                sha: 'ccc3333',
                short_sha: 'ccc3333',
                subject: 'HS2-DEMO: begin the later review bundle',
                committed_at: '2026-09-02T09:00:00Z',
              },
              {
                sha: 'bbb2222',
                short_sha: 'bbb2222',
                subject: 'HS2-DEMO: complete the initial review bundle',
                committed_at: '2026-09-02T08:00:00Z',
              },
              {
                sha: 'aaa1111',
                short_sha: 'aaa1111',
                subject: 'HS2-DEMO: begin the initial review bundle',
                committed_at: '2026-09-02T07:00:00Z',
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample
        label="Remote Device"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview
          hostActionsAvailable={false}
          review={{
            difftool: 'Meld',
            truncated: false,
            ranges: [],
            commits: [
              {
                sha: 'bbb',
                short_sha: 'bbbbbbb',
                subject: 'HS2-DEMO: diff tool opens only on the host',
                committed_at: '2026-09-02T07:00:00Z',
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample
        label="Not Configured"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview
          review={{
            truncated: false,
            ranges: [],
            commits: [
              {
                sha: 'aaa',
                short_sha: 'aaaaaaa',
                subject: 'HS2-DEMO: readable without a tool',
                committed_at: '2026-09-02T07:00:00Z',
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample
        label="Empty"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview review={{ difftool: 'Meld', truncated: false, ranges: [], commits: [] }} />
      </CatalogExample>
      <CatalogExample
        label="Follow-Ups — Link Existing Ticket"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        {/* The Inspector's Follow-Ups header action opens the link dialog (HS2-MCGCPQ). */}
        <TicketCodeReview
          followUpLink={{ enabled: true }}
          review={{
            difftool: 'Meld',
            truncated: false,
            ranges: [],
            commits: [],
            follow_ups: [
              {
                target: { project_id: 'hotsheet2', connection_id: 'hs2-git', native_id: 'follow-up' },
                state: 'resolved',
                slug: 'HS2-8WG3W9',
                title: 'Measure render cost after the stability fix',
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample
        label="Follow-Ups — Unsupported Provider"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview
          followUpLink={{
            enabled: false,
            disabledReason: 'GitHub Issues tickets cannot record follow-up links. Only Hot Sheet Git tickets can.',
          }}
          review={{ difftool: 'Meld', truncated: false, ranges: [], commits: [] }}
        />
      </CatalogExample>
      <CatalogExample
        label="Loading / Error"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketCodeReview loading message="The repository is temporarily unavailable." />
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
    'ticket-category-select': { catalogExamples: true, Demo: TicketCategorySelectDemo },
    'ticket-priority-select': { catalogExamples: true, Demo: TicketPrioritySelectDemo },
    'ticket-status-menu': { catalogExamples: true, Demo: TicketStatusMenuDemo },
    'ticket-info-panel': { catalogExamples: true, Demo: TicketInfoPanelDemo },
    'ticket-timeline': { catalogExamples: true, Demo: TicketTimelineDemo },
    'ticket-code-review': { catalogExamples: true, Demo: TicketCodeReviewDemo },
    'ticket-blockers': { catalogExamples: true, Demo: TicketBlockersDemo },
    'ticket-attachments': { catalogExamples: true, Demo: TicketAttachmentsDemo },
    'attachment-gallery': { catalogExamples: true, Demo: AttachmentGalleryDemo },
  },
  wire: wireTicketMetadataDemo,
};
