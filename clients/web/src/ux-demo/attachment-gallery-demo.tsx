import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Row } from '@kerfjs/ui/row';

import { AttachmentContextMenu } from '../components/attachment-context-menu';
import { AttachmentGallery } from '../components/attachment-gallery';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule } from './demo-module';
import {
  attachmentDemoMenu,
  demoImages,
  galleryDemoDrawMode,
  galleryDemoFailureKind,
  galleryDemoGeometry,
  galleryDemoMarkup,
  galleryDemoMuted,
  galleryDemoPlayhead,
  galleryDemoPlaying,
  galleryDemoSaveState,
  galleryDemoScale,
  galleryDemoSelectedAnnotation,
  galleryDemoUrl,
  galleryDemoVideoAnnotations,
  galleryDemoVolume,
  galleryDemoVolumeOpen,
  imageAnnotations,
  narrowDemoImage,
  shapeShowcaseAnnotations,
  videoDemoImage,
} from './ticket-metadata-demo';

export function AttachmentGalleryDemo() {
  const galleryMenu = attachmentDemoMenu.value,
    video = galleryDemoUrl.value === videoDemoImage.url,
    animatedSvg = galleryDemoUrl.value === narrowDemoImage.url,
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
          saveState={galleryDemoSaveState.value}
          failureKind={galleryDemoFailureKind.value}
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
        <Row wrap>
          <Button action={DEMO_ACTIONS.openGalleryDemo.value}>Open Gallery</Button>
          <Button action={DEMO_ACTIONS.openGalleryConflictDemo.value}>Open Revision Conflict</Button>
          <Button action={DEMO_ACTIONS.openGalleryRefreshDemo.value}>Open Attachment Reload</Button>
          <Button action={DEMO_ACTIONS.openGalleryRefreshFailureDemo.value}>Open Reload Failure</Button>
        </Row>
      )}
      {galleryMenu?.origin === 'gallery' && (
        <AttachmentContextMenu x={galleryMenu.x} y={galleryMenu.y} kind={galleryMenu.kind} />
      )}
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from ticket-metadata-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'attachment-gallery': { catalogExamples: true, Demo: AttachmentGalleryDemo },
  },
};
