import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import type { MediaAnnotation } from '../api';
import type { GalleryAnnotationTool } from '../gallery-annotation-editor';
import { defined } from '../test-defined';
import {
  AttachmentGallery,
  attachmentGalleryAnnotationTolerance,
  attachmentGalleryAnnotationVisible,
  attachmentGalleryArrowEnds,
  attachmentGalleryBadgeStyle,
  attachmentGalleryDefaultRange,
  attachmentGalleryDisplayBox,
  attachmentGalleryImageIndex,
  attachmentGalleryKeyboardAction,
  attachmentGallerySelectionUrl,
  attachmentGalleryShapePath,
  attachmentGalleryShiftUrl,
  attachmentGallerySwipeDirection,
  attachmentGallerySwipeGesture,
  attachmentGalleryZoomModel,
  attachmentGalleryZoomStops,
  releaseAttachmentGalleryVideo,
} from './attachment-gallery';
import { GalleryVolumePanel } from './gallery-volume-panel';

describe('AttachmentGallery', () => {
  it('HS2-58BJ0P renders a straight arrow in a box grown around its line, leaving other shapes alone', () => {
    const straight: MediaAnnotation = {
      id: 'arrow',
      x: 2000,
      y: 5000,
      width: 3000,
      height: 1,
      text: '',
      shape: {
        type: 'arrow',
        points: [
          { x: 2000, y: 5000 },
          { x: 5000, y: 5000 },
        ],
      },
    };
    expect(attachmentGalleryDisplayBox(straight)).toMatchObject({ x: 2000, width: 3000, y: 4950.5, height: 100 });
    expect(attachmentGalleryShapePath(attachmentGalleryDisplayBox(straight))).toBe('M 0,495 L 1000,495');
    const slanted = { ...straight, height: 400 };
    expect(attachmentGalleryDisplayBox(slanted)).toBe(slanted);
    const rect: MediaAnnotation = { id: 'r', x: 1, y: 1, width: 1, height: 1, text: '' };
    expect(attachmentGalleryDisplayBox(rect)).toBe(rect);
  });

  const images = [
    { id: 'a', name: 'a.png', url: '/a.png' },
    { id: 'b', name: 'b.svg', url: '/b.svg' },
  ];
  it('shows an original image and crop rectangle only in crop mode', () => {
    const markup = String(
      AttachmentGallery({
        images,
        activeUrl: '/a.png',
        markup: true,
        cropEnabled: true,
        cropMode: true,
        imageUrl: '/a.png/original',
        crop: { x: 100, y: 50, width: 200, height: 100 },
        originalWidth: 1000,
        originalHeight: 500,
      }),
    );
    expect(markup).toContain('src="/a.png/original"');
    expect(markup).toContain('aria-label="Crop selection"');
    expect(markup).toContain('left:10%;top:10%;width:20%;height:20%');
    expect(markup).toContain('aria-label="Finish crop"');
    expect(markup).toContain('aria-label="Restore full image"');
    expect(markup).not.toContain('aria-label="Add rectangle"');
    expect(markup).toContain(
      'data-position="bottom-start" data-placement="floating" role="toolbar" aria-label="Media Crop"',
    );
    expect(markup).toMatch(/data-component="toolbar-control-group"[^>]*aria-label="Media Crop"/);
    expect(markup).toMatch(/data-selected-chrome="filled"[^>]*data-selected-tone="brand"/);
    expect(markup).toMatch(/aria-label="Finish crop"[^>]*aria-pressed="true"/);
    expect(markup).toContain('data-lucide="crop"');
    expect(markup).toContain('data-lucide="rotate-ccw"');
  });
  it('uses named Lucide tools while preserving each selected markup action', () => {
    const tools = {
      select: ['mouse-pointer-2', 'Select annotation'],
      freehand: ['pencil-line', 'Draw freehand'],
      arrow: ['move-up-right', 'Add arrow'],
      insertion: ['chevron-up', 'Add insertion mark'],
      strike: ['square-x', 'Add strike-through'],
    } as const;
    for (const [tool, [icon, label]] of Object.entries(tools)) {
      const markup = String(
        AttachmentGallery({ images, activeUrl: '/a.png', markup: true, tool: tool as GalleryAnnotationTool }),
      );
      expect(markup).toMatch(new RegExp(`data-tool="${tool}"[^>]*aria-label="${label}"[^>]*aria-pressed="true"`));
      expect(markup).toContain(`data-lucide="${icon}"`);
      expect(markup).not.toMatch(new RegExp(`data-tool="${tool}"[^>]*>[VFAIS]<`));
    }
    const markup = String(AttachmentGallery({ images, activeUrl: '/a.png', markup: true }));
    expect(markup).toContain('data-lucide="add-rectangle"');
    expect(markup.indexOf('data-tool="select"')).toBeLessThan(markup.indexOf('aria-label="Add rectangle"'));
  });
  it('offers retry and discard controls after a failed markup save', () => {
    const failed = String(AttachmentGallery({ images, activeUrl: '/a.png', markup: true, saveState: 'failed' }));
    expect(failed).toContain('Markup was not saved. Retry or discard your changes.');
    expect(failed).toContain('data-action="retry-gallery-save"');
    expect(failed).toContain('data-action="discard-gallery-save"');
    const saving = String(AttachmentGallery({ images, activeUrl: '/a.png', saveState: 'saving' }));
    expect(saving).toContain('Saving markup…');
    expect(saving).not.toContain('data-action="retry-gallery-save"');
  });
  it('shows conflict and refresh failure in the gallery and removes actions during the reload (HS2-MPVP8H)', () => {
    const props = { images, activeUrl: '/a.png', markup: true };
    const conflict = String(AttachmentGallery({ ...props, saveState: 'failed', failureKind: 'conflict' }));
    expect(conflict).toContain('The attachment changed since you opened it.');
    expect(conflict).toContain('data-action="retry-gallery-save"');
    expect(conflict).toContain('data-action="discard-gallery-save"');
    const failure = String(AttachmentGallery({ ...props, saveState: 'failed', failureKind: 'refresh' }));
    expect(failure).toContain('Could not load the changed attachment. Try Discard Changes again.');
    const refreshing = String(AttachmentGallery({ ...props, saveState: 'refreshing', failureKind: 'conflict' }));
    expect(refreshing).toContain('Loading the current attachment…');
    expect(refreshing).toContain('data-tone="info"');
    expect(refreshing).not.toContain('data-action="retry-gallery-save"');
    expect(refreshing).not.toContain('data-action="discard-gallery-save"');
  });
  it('scopes the invariant inverse palette to gallery chrome without recoloring source media (HS2-1CACB4)', () => {
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).toMatch(/\.attachment-gallery \{[^}]*color-scheme: only light;/);
    expect(css.match(/color-scheme:/g)).toHaveLength(1);
    expect(css).not.toMatch(/:root|prefers-color-scheme|filter:\s*(?:invert|brightness|contrast)/);
    for (const name of ['a.png', 'clip.mp4']) {
      const markup = String(
        AttachmentGallery({ images: [{ id: 'media', name, url: `/${name}` }], activeUrl: `/${name}` }),
      );
      expect(markup).toContain('class="attachment-gallery"');
      expect(markup).toContain(`src="/${name}"`);
      expect(markup).toContain('data-tone="dark"');
    }
  });
  it("leaves its toolbar buttons' disabled state to Kerf's ToolbarControlGroup (KF-FTADQT, HS2-0MH5V1)", () => {
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).not.toContain(':disabled');
    expect(css).not.toContain('cursor: default');
    const markup = String(AttachmentGallery({ images, activeUrl: '/a.png' }));
    expect(markup).toMatch(/<button[^>]*aria-label="Zoom Out"[^>]*disabled/);
    expect(markup).not.toContain('attachment-gallery__control');
  });
  it('bounds the notes rail tracks so a long note wraps instead of overflowing (HS2-JF94J1)', () => {
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    for (const selector of [
      '\\.attachment-gallery__notes',
      '\\.attachment-gallery__editor',
      '\\.attachment-gallery__note-field',
    ])
      expect(css).toMatch(new RegExp(`${selector} \\{[^}]*grid-template-columns: minmax\\(0, 1fr\\);`));
    expect(css).toMatch(/\.attachment-gallery__editor textarea \{[^}]*max-width: 100%;/);
  });
  it('keeps full-screen media and its sizing wrapper square-cornered', () => {
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).toMatchSource(/\.attachment-gallery__media-wrap \{[^}]*border-radius:0/);
    expect(css).toMatchSource(/\.attachment-gallery__media-wrap :is\(img,video\) \{[^}]*border-radius:0/);
  });
  it('uses canonical gallery-chrome spacing while keeping media-control geometry explicit', () => {
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).not.toContain('--wa-space-');
    expect(css).not.toMatch(/\.attachment-gallery__toolbar \{[^}]*padding:/);
    expect(css).toMatchSource(/__toolbar \{[^}]*--kui-toolbar-trailing-gap: var\(--kui-space-m\)/);
    // One toolbar block, not a duplicate selector (HS2-R30PTA).
    expect(css.match(/^\.attachment-gallery__toolbar \{/gm)).toHaveLength(1);
    expect(css).not.toContain('.kui-toolbar__trailing');
    expect(css).toMatch(/__canvas \{[^}]*padding: var\(--kui-space-l\)/);
    expect(css).toMatchSource(
      /__footer \{[^}]*padding:var\(--kui-space-xs\) calc\(var\(--kui-space-m\) \+ var\(--hotsheet-safe-area-right, 0px\)\) calc\(var\(--kui-space-m\) \+ var\(--hotsheet-safe-area-bottom, 0px\)\) calc\(var\(--kui-space-m\) \+ var\(--hotsheet-safe-area-left, 0px\)\)[^}]*gap:var\(--kui-space-xs\)/,
    );
    expect(css).not.toMatch(/__timeline \{[^}]*grid-template-columns/);
    // Kerf AnchoredSurface tone="dark" owns the volume popup chrome; the app styles only its content (HS2-HTRFDS).
    expect(css).not.toContain('__volume-popup');
    expect(css).toMatchSource(/__volume-panel \{[^}]*display:grid[^}]*gap:var\(--kui-space-xs\)/);
    expect(css).not.toMatch(/__volume-panel \{[^}]*(padding|background|border-radius|box-shadow):/);
    // Media-control icons take their size from LucideIcon, not a gallery-wide svg rule that would reach
    // into Kerf's toolbars (HS2-PK1C1X).
    expect(css).not.toMatch(/\.attachment-gallery svg|\.attachment-gallery button|\.attachment-gallery video/);
    const video = String(
      AttachmentGallery({ images: [{ id: 'clip', name: 'clip.mp4', url: '/clip.mp4' }], activeUrl: '/clip.mp4' }),
    );
    expect(video).toContain('class="attachment-gallery__video"');
    // Playback and volume are native buttons in dark Kerf ToolbarControlGroups, and the mute row is a
    // Kerf ListItem, so Kerf owns their geometry and icon size (HS2-1FRWAJ).
    expect(video).toMatch(/aria-label="Playback"[^>]*data-tone="dark"[^>]*data-single="true"/);
    expect(video).toMatch(/aria-label="Volume"[^>]*data-tone="dark"[^>]*data-single="true"/);
    expect(String(GalleryVolumePanel({ volume: 1, muted: false }))).toMatch(
      /data-component="list-item" data-action="toggle-gallery-muted"/,
    );
    expect(css).not.toMatch(/__playback|__volume > button|__volume-panel > button/);
    expect(css).toMatchSource(/__annotation i \{[^}]*width:remify\(12px\); height:remify\(12px\)/);
    expect(css).toMatchSource(/__range-handle \{[^}]*width:remify\(16px\); height:remify\(32px\)/);
  });
  it('shows the active image with accessible cyclic navigation controls', () => {
    const markup = String(AttachmentGallery({ images, activeUrl: '/b.svg' }));
    expect(markup).toContain('<dialog');
    expect(markup).toContain('Image 2 of 2: b.svg');
    expect(markup).toContain('data-action="previous-gallery-image"');
    expect(markup).toContain('data-action="next-gallery-image"');
    expect(markup).toContain('src="/b.svg"');
    expect(markup).toContain('data-action="open-gallery-attachment-menu"');
    // The footer is an app-owned balanced grid; each cell hosts its own Kerf Toolbar around one control
    // group, so no Kerf root carries an app class (KUI-L022).
    expect(markup).toContain(
      '<div class="attachment-gallery__footer-actions" data-markup="false" data-has-crop="false" data-crop-mode="false"><div class="kui-floating-toolbar" data-component="floating-toolbar" data-position="bottom-end"',
    );
    expect(markup).toContain('<div class="attachment-gallery__toolbar"><header class="kui-toolbar"');
    expect(markup.match(/data-component="toolbar-control-group"/g)).toHaveLength(4);
    // The header groups use dark tone; the floating footer inherits FloatingToolbar's dark scheme.
    expect(markup.match(/data-tone="dark"/g)).toHaveLength(4);
    expect(markup).toMatch(/class="kui-toolbar-text attachment-gallery__filename"[^>]*data-tone="dark"/);
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).not.toContain('.attachment-gallery__filename {');
    const markupMode = String(AttachmentGallery({ images, activeUrl: '/b.svg', markup: true }));
    expect(markupMode).toContain(
      'data-position="bottom" data-placement="floating" role="toolbar" aria-label="Media Markup"',
    );
    expect(markupMode.match(/data-component="toolbar-control-group"/g)).toHaveLength(5);
    expect(markupMode.match(/data-tone="dark"/g)).toHaveLength(4);
  });
  it('cycles previous and next from canonical URLs and aliases', () => {
    const aliased = [
      defined(images[0]),
      { ...defined(images[1]), aliases: ['/tickets/HS2-DEMO/attachments/by-name/b.svg'] },
    ];
    expect(attachmentGalleryShiftUrl(aliased, '/b.svg', -1)).toBe('/a.png');
    expect(attachmentGalleryShiftUrl(aliased, '/a.png', 1)).toBe('/b.svg');
    expect(attachmentGalleryShiftUrl(aliased, '/tickets/HS2-DEMO/attachments/by-name/b.svg', 1)).toBe('/a.png');
    expect(attachmentGalleryShiftUrl(aliased, '/missing.png', 1)).toBeUndefined();
  });
  it('selects an attachment through its Markdown by-name URL alias', () => {
    const aliased = [
      defined(images[0]),
      { ...defined(images[1]), aliases: ['/tickets/HS2-DEMO/attachments/by-name/b.svg'] },
    ];
    const alias = '/tickets/HS2-DEMO/attachments/by-name/b.svg';
    expect(attachmentGalleryImageIndex(aliased, alias)).toBe(1);
    expect(String(AttachmentGallery({ images: aliased, activeUrl: alias }))).toContain('Image 2 of 2: b.svg');
  });
  it('uses durable attachment identity before an ambiguous shared alias', () => {
    const ambiguous = [
      { ...defined(images[0]), ticket: 'HS2-DEMO', attachmentId: 'A1', aliases: ['/shared.png'] },
      { ...defined(images[1]), ticket: 'HS2-DEMO', attachmentId: 'A2', aliases: ['/shared.png'] },
    ];
    expect(
      attachmentGallerySelectionUrl(ambiguous, {
        url: '/shared.png',
        attachmentId: 'A2',
        ticket: 'HS2-DEMO',
        name: 'b.svg',
      }),
    ).toBe('/b.svg');
    expect(attachmentGallerySelectionUrl(ambiguous, { url: '/shared.png', ticket: 'HS2-DEMO', name: 'b.svg' })).toBe(
      '/b.svg',
    );
    expect(attachmentGallerySelectionUrl(ambiguous, { url: '/shared.png' })).toBe('/a.png');
  });
  it('renders the decoded first video frame while paused with only the custom playback and volume controls', () => {
    const markup = String(
      AttachmentGallery({
        images: [
          { id: 'video', name: 'walkthrough.mp4', url: '/walkthrough.mp4', thumbnailUrl: '/walkthrough-poster.jpg' },
        ],
        activeUrl: '/walkthrough.mp4',
      }),
    );
    expect(markup).toContain('Video 1 of 1: walkthrough.mp4');
    expect(markup).toContain('<video');
    expect(markup).not.toMatch(/<video[^>]*\scontrols(?:[=\s>])/);
    expect(markup).not.toContain('autoplay');
    expect(markup).toContain('data-gallery-media="true"');
    expect(markup).toContain('name="gallery-playhead"');
    expect(markup).toContain('data-action="toggle-gallery-playback"');
    expect(markup).toContain('src="/walkthrough.mp4"');
    expect(markup).toContain('preload="auto"');
    expect(markup).not.toContain('poster=');
    expect(markup).not.toContain('data-video-poster-url');
    expect(markup).toContain('data-action="toggle-gallery-volume"');
    // The popup content lives in a Kerf AnchoredSurface, not the gallery markup (HS2-HTRFDS).
    expect(markup).not.toContain('name="gallery-volume"');
    expect(markup).toContain('aria-expanded="false"');
    const panel = String(GalleryVolumePanel({ volume: 0.4, muted: false }));
    expect(panel).toContain('data-action="toggle-gallery-muted"');
    expect(panel).toContain('name="gallery-volume"');
    expect(panel).toContain('value="0.4"');
  });
  it('keeps the click-open volume popup rendered until an outside interaction closes it', () => {
    const markup = String(
      AttachmentGallery({
        images: [{ id: 'video', name: 'walkthrough.mp4', url: '/walkthrough.mp4' }],
        activeUrl: '/walkthrough.mp4',
        volumeOpen: true,
        muted: true,
      }),
    );
    expect(markup).toContain('aria-expanded="true"');
    expect(markup).toContain('data-lucide="volume-x"');
    expect(String(GalleryVolumePanel({ volume: 1, muted: true }))).toContain('aria-label="Unmute video"');
    expect(String(GalleryVolumePanel({ volume: 0, muted: false }))).toContain('aria-label="Unmute video"');
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).not.toContain(':focus-within');
    expect(css).not.toContain(':hover,:focus-within');
  });
  it('renders selected normalized rectangles, resize handles, and draggable video range brackets in markup mode', () => {
    const markup = String(
      AttachmentGallery({
        images: [{ id: 'video', name: 'walkthrough.mp4', url: '/walkthrough.mp4' }],
        activeUrl: '/walkthrough.mp4',
        markup: true,
        drawMode: true,
        selectedAnnotation: 'annotation-1',
        playheadMs: 1_500,
        durationMs: 10_000,
        annotations: [
          {
            id: 'annotation-1',
            x: 1000,
            y: 2000,
            width: 3000,
            height: 2500,
            start_ms: 1000,
            end_ms: 2000,
            text: 'Check **this**',
          },
        ],
      }),
    );
    expect(markup).toContain('data-action="toggle-gallery-draw"');
    expect(markup.match(/data-action="select-gallery-tool"/g)).toHaveLength(5);
    expect(markup).toContain('aria-label="Annotation note"');
    expect(markup).toContain('data-action="toggle-gallery-intent"');
    expect(markup).toContain('comment (default)');
    // Intent toggles are Kerf multi-select ChoiceChips: native checkboxes, the implicit default checked
    // (KF-6VV36X, HS2-HTRFDS).
    expect(markup).toMatch(
      /data-component="choice-chips"[^>]*aria-label="Annotation intents"|aria-label="Annotation intents"[^>]*data-component="choice-chips"/,
    );
    expect(
      markup.match(/type="checkbox"[^>]*name="gallery-intents"|name="gallery-intents"[^>]*type="checkbox"/g),
    ).toHaveLength(7);
    expect(markup).toMatch(/value="comment"[^>]*checked|checked[^>]*value="comment"/);
    expect(markup).toContain('data-action="delete-gallery-annotation"');
    expect(markup).not.toContain('data-action="set-gallery-range-start"');
    expect(markup).toContain('data-gallery-range-handle="start"');
    expect(markup).toContain('data-gallery-range-handle="end"');
    expect(markup).toContain('Annotation range start at 0:01');
    expect(markup).toContain('Annotation range end at 0:02');
    expect(markup).toContain('--annotation-start:10%;--annotation-end:20%');
    expect(markup).toContain('data-selected="true" data-has-range="true"');
    expect(markup).toContain('left:10%;top:20%;width:30%;height:25%');
    expect(markup).toContain('data-annotation-handle="se"');
    expect(markup).toContain('Check **this**');
    expect(markup).toContain('aria-label="Finish markup, 1 annotation"');
    expect(markup).toContain('attachment-gallery__annotation-count');
    // Kerf owns the count pill and the pressed chrome: a solid info Badge and aria-pressed toggles in
    // groups with filled selected chrome, not an app pressed class (HS2-5B8FMA).
    expect(markup).toMatch(
      /attachment-gallery__annotation-count[^>]*>\s*<span[^>]*data-component="badge"[^>]*data-appearance="solid"/u,
    );
    expect(markup).toMatch(/data-action="toggle-gallery-markup"[^>]*aria-pressed="true"/u);
    expect(markup).not.toContain('attachment-gallery__pressed');
    expect(markup.match(/data-selected-chrome="filled"/g)?.length).toBeGreaterThanOrEqual(2);
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).not.toContain('attachment-gallery__pressed');
    expect(css).not.toMatch(/display: flex !important/u);
  });
  it('draws every shape, colours primary intents, and keeps ticket-wide badges on the media', () => {
    const base: MediaAnnotation = { id: 'mark', x: 1000, y: 2000, width: 3000, height: 4000, text: '' };
    const rect = { ...base, id: 'rect', intents: ['comment', 'bug'] };
    const strike = { ...base, id: 'strike', shape: { type: 'strike' as const } };
    const freehand = {
      ...base,
      id: 'freehand',
      shape: {
        type: 'freehand' as const,
        points: [
          { x: 1000, y: 2000 },
          { x: 4000, y: 2000 },
          { x: 4000, y: 6000 },
        ],
      },
    };
    const arrow = {
      ...base,
      id: 'arrow',
      shape: {
        type: 'arrow' as const,
        points: [
          { x: 1000, y: 2000 },
          { x: 4000, y: 6000 },
        ],
      },
    };
    const insertion = {
      ...base,
      id: 'insert',
      shape: { type: 'insertion' as const, point: { x: 1000, y: 2000 } },
      text: 'Add **detail**',
    };
    expect(attachmentGalleryShapePath(rect)).toBe('M 0,0 H 1000 V 1000 H 0 Z');
    expect(attachmentGalleryShapePath(freehand)).toBe('M 0,0 L 1000,0 L 1000,1000 Z');
    expect(attachmentGalleryShapePath({ ...freehand, shape: { ...freehand.shape, closed: false } })).not.toContain(
      ' Z',
    );
    expect(attachmentGalleryShapePath(arrow)).toBe('M 0,0 L 1000,1000');
    expect(attachmentGalleryShapePath(insertion)).toContain('M 5,4 H 23');
    expect(attachmentGalleryBadgeStyle(arrow)).toContain('calc(10% - 20px)');
    expect(attachmentGalleryBadgeStyle(insertion)).toContain('calc(20% - 20px)');
    const markup = String(
      AttachmentGallery({
        images,
        activeUrl: '/a.png',
        markup: true,
        selectedAnnotation: 'insert',
        annotationNumberOffset: 2,
        annotations: [rect, strike, freehand, arrow, insertion],
      }),
    );
    for (const shape of ['rect', 'strike', 'freehand', 'arrow', 'insertion'])
      expect(markup).toContain(`data-shape="${shape}"`);
    for (const color of ['red', 'purple', 'blue', 'teal', 'green'])
      expect(markup).toContain(`data-intent-color="${color}"`);
    expect(markup).toContain('aria-label="Annotation 3, rect, comment, bug"');
    expect(markup).toContain('aria-label="Annotation 7, insertion, insert: Add **detail**"');
    expect(markup).toContain('aria-label="Annotation 7 Note"');
    expect(markup).toContain('<strong>detail</strong>');
    expect(markup).toContain('class="attachment-gallery__annotation-arrow-head"');
    expect(attachmentGalleryArrowEnds(arrow, 800, 600)).toMatchObject([
      { style: 'closed', path: expect.stringContaining('L 1000,1000') },
    ]);
    expect(attachmentGalleryArrowEnds(arrow, 800, 600)).not.toEqual(attachmentGalleryArrowEnds(arrow, 1600, 1200));
    const styledArrow: MediaAnnotation = {
      ...arrow,
      shape: { ...arrow.shape, startHead: 'flat', endHead: 'openCircle' },
    };
    expect(attachmentGalleryArrowEnds(styledArrow, 800, 600)).toMatchObject([
      { style: 'flat', path: expect.stringContaining('L') },
      { style: 'openCircle', ellipse: { rx: expect.any(Number), ry: expect.any(Number) } },
    ]);
    const styledMarkup = String(
      AttachmentGallery({
        images,
        activeUrl: '/a.png',
        markup: true,
        selectedAnnotation: 'arrow',
        annotations: [styledArrow],
      }),
    );
    expect(styledMarkup).toContain('data-head="flat"');
    expect(styledMarkup).toContain('data-head="openCircle"');
    expect(styledMarkup).toContain('aria-label="Start arrow head"');
    expect(styledMarkup).toContain('aria-label="End arrow head"');
    const wingDistance = (width: number, height: number) => {
      const wing = defined(attachmentGalleryArrowEnds(arrow, width, height)[0]).path!.match(
        /^M ([\d.-]+),([\d.-]+) L 1000,1000/,
      )!;
      return Math.hypot(
        ((1000 - Number(wing[1])) * arrow.width * width) / 10_000 / 1000,
        ((1000 - Number(wing[2])) * arrow.height * height) / 10_000 / 1000,
      );
    };
    expect(wingDistance(800, 600)).toBeCloseTo(wingDistance(1600, 1200), 5);
    expect(markup).toContain('class="attachment-gallery__annotation-badge"');
    expect(markup).toContain('>7</span>');
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).toContain('vector-effect: non-scaling-stroke');
    expect(attachmentGalleryBadgeStyle(rect)).toContain('left:clamp');
  });
  it('renders range handles only for the currently selected timed annotation', () => {
    const annotations = [
      { id: 'first', x: 100, y: 100, width: 1000, height: 1000, start_ms: 1000, end_ms: 2000, text: 'First' },
      { id: 'second', x: 200, y: 200, width: 1000, height: 1000, start_ms: 3000, end_ms: 4000, text: 'Second' },
    ];
    const selected = String(
      AttachmentGallery({
        images: [{ id: 'video', name: 'clip.mp4', url: '/clip.mp4' }],
        activeUrl: '/clip.mp4',
        markup: true,
        selectedAnnotation: 'second',
        playheadMs: 3000,
        durationMs: 10_000,
        annotations,
      }),
    );
    expect(selected.match(/data-gallery-range-handle=/g)).toHaveLength(2);
    expect(selected).toContain('data-annotation-id="second" style="left:30%"');
    const deselected = String(
      AttachmentGallery({
        images: [{ id: 'video', name: 'clip.mp4', url: '/clip.mp4' }],
        activeUrl: '/clip.mp4',
        markup: true,
        playheadMs: 3000,
        durationMs: 10_000,
        annotations,
      }),
    );
    expect(deselected).not.toContain('data-gallery-range-handle=');
    // The notes rail lists each annotation as a Kerf pressed ListItem (HS2-RSBVSZ).
    const rail = selected.slice(
      selected.indexOf('attachment-gallery__notes-list'),
      selected.indexOf('attachment-gallery__footer'),
    );
    expect(rail.match(/data-component="list-item"/g)).toHaveLength(2);
    expect(rail).toMatch(/data-annotation-id="second"[^>]*>|aria-pressed="true"[^>]*data-annotation-id="second"/);
    expect(rail).toMatch(/aria-pressed="false"/);
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).not.toContain('.attachment-gallery__notes-list button');
    expect(css).toMatch(/\.attachment-gallery__notes-list \{[^}]*--kui-list-item-selected-background:/);
  });
  it('uses a duration-scaled review tolerance around timed rectangles', () => {
    const range = { id: 'range', x: 0, y: 0, width: 1, height: 1, start_ms: 10_000, end_ms: 20_000, text: '' };
    expect(attachmentGalleryAnnotationTolerance(20_000)).toBe(1000);
    expect(attachmentGalleryAnnotationTolerance(200_000)).toBe(2000);
    expect(attachmentGalleryAnnotationVisible(range, 9000, 20_000)).toBe(true);
    expect(attachmentGalleryAnnotationVisible(range, 21_000, 20_000)).toBe(true);
    expect(attachmentGalleryAnnotationVisible(range, 8999, 20_000)).toBe(false);
    expect(attachmentGalleryAnnotationVisible(range, 21_001, 20_000)).toBe(false);
    expect(attachmentGalleryAnnotationVisible({ ...range, start_ms: 15_000, end_ms: 15_000 }, 14_000, 20_000)).toBe(
      true,
    );
    expect(readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8')).toContainSource(
      '.attachment-gallery__annotation[hidden] { display:none; }',
    );
  });
  it('defaults new timed annotations to five percent on each side and clamps media edges', () => {
    expect(attachmentGalleryDefaultRange(5000, 10_000)).toEqual({ start_ms: 4500, end_ms: 5500 });
    expect(attachmentGalleryDefaultRange(100, 10_000)).toEqual({ start_ms: 0, end_ms: 600 });
    expect(attachmentGalleryDefaultRange(9900, 10_000)).toEqual({ start_ms: 9400, end_ms: 10_000 });
    expect(attachmentGalleryDefaultRange(-100, 10_000)).toEqual({ start_ms: 0, end_ms: 500 });
  });
  it('maps standard playback and frame-jogging keys with bounded repeated transitions', () => {
    expect(attachmentGalleryKeyboardAction(' ', 1500, 6000)).toEqual({ kind: 'toggle-playback' });
    expect(attachmentGalleryKeyboardAction('k', 1500, 6000)).toEqual({ kind: 'toggle-playback' });
    expect(attachmentGalleryKeyboardAction('ArrowRight', 1500, 6000)).toEqual({ kind: 'seek', playheadMs: 1533 });
    expect(attachmentGalleryKeyboardAction('ArrowLeft', 0, 6000)).toEqual({ kind: 'seek', playheadMs: 0 });
    expect(attachmentGalleryKeyboardAction('ArrowRight', 1500, 6000, true)).toEqual({ kind: 'seek', playheadMs: 2500 });
    expect(attachmentGalleryKeyboardAction('j', 500, 6000)).toEqual({ kind: 'seek', playheadMs: 0 });
    expect(attachmentGalleryKeyboardAction('l', 5500, 6000)).toEqual({ kind: 'seek', playheadMs: 6000 });
    expect(attachmentGalleryKeyboardAction('Home', 5500, 6000)).toEqual({ kind: 'seek', playheadMs: 0 });
    expect(attachmentGalleryKeyboardAction('End', 500, 6000)).toEqual({ kind: 'seek', playheadMs: 6000 });
    expect(attachmentGalleryKeyboardAction('Escape', 500, 6000)).toBeUndefined();
    let playhead = 5990;
    for (let index = 0; index < 4; index++) {
      const action = attachmentGalleryKeyboardAction('ArrowRight', playhead, 6000);
      if (action?.kind === 'seek') playhead = action.playheadMs;
    }
    expect(playhead).toBe(6000);
  });
  it('arbitrates gallery swipes away from controls, markup, and zoom panning', () => {
    const start = {
      pointerId: 7,
      clientX: 200,
      clientY: 100,
      button: 0,
      markup: false,
      stage: true,
      interactive: false,
      horizontallyScrollable: false,
    };
    const gesture = attachmentGallerySwipeGesture(start);
    expect(gesture).toEqual({ pointerId: 7, startX: 200, startY: 100 });
    expect(attachmentGallerySwipeDirection(gesture, 7, 140, 102)).toBe(1);
    expect(attachmentGallerySwipeDirection(gesture, 7, 260, 102)).toBe(-1);
    expect(attachmentGallerySwipeDirection(gesture, 7, 160, 102)).toBeUndefined();
    expect(attachmentGallerySwipeDirection(gesture, 7, 140, 170)).toBeUndefined();
    expect(attachmentGallerySwipeDirection(gesture, 8, 140, 102)).toBeUndefined();
    for (const disabled of [
      { interactive: true },
      { markup: true },
      { stage: false },
      { horizontallyScrollable: true },
      { button: 2 },
    ])
      expect(attachmentGallerySwipeGesture({ ...start, ...disabled })).toBeUndefined();
  });
  it('releases every video resource in deterministic browser cleanup order', () => {
    const calls: string[] = [],
      resource = {
        srcObject: {} as MediaProvider | null,
        pause() {
          calls.push('pause');
        },
        removeAttribute(name: string) {
          calls.push(`remove:${name}`);
        },
        load() {
          calls.push('load');
        },
      };
    releaseAttachmentGalleryVideo(resource);
    expect(calls).toEqual(['pause', 'remove:src', 'load']);
    expect(resource.srcObject).toBeNull();
  });
  it('uses the same point/range controls for animated SVG annotations', () => {
    const markup = String(
      AttachmentGallery({
        images: [{ id: 'svg', name: 'animated.svg', url: '/animated.svg' }],
        activeUrl: '/animated.svg',
        markup: true,
        playheadMs: 500,
        durationMs: 2000,
        annotations: [{ id: 'point', x: 100, y: 100, width: 1000, height: 1000, start_ms: 500, end_ms: 500, text: '' }],
        selectedAnnotation: 'point',
      }),
    );
    expect(markup).toContain('name="gallery-playhead"');
    expect(markup).toContain('data-gallery-range-handle="start"');
    expect(markup).toContain('aria-label="Annotation 1, rect, comment"');
  });
  it('renders wireframe-like annotation ticks that seek to their times', () => {
    const markup = String(
      AttachmentGallery({
        images: [{ id: 'video', name: 'walkthrough.mp4', url: '/walkthrough.mp4' }],
        activeUrl: '/walkthrough.mp4',
        durationMs: 10_000,
        annotations: [
          { id: 'point', x: 0, y: 0, width: 100, height: 100, start_ms: 2500, end_ms: 2500, text: 'Point' },
          { id: 'range', x: 0, y: 0, width: 100, height: 100, start_ms: 5000, end_ms: 7000, text: 'Range' },
        ],
      }),
    );
    expect(markup.match(/data-action="seek-gallery-annotation"/g)).toHaveLength(2);
    expect(markup).toContain('--annotation-start:25%');
    expect(markup).toContain('--annotation-start:50%;--annotation-end:70%');
    expect(readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8')).toContainSource(
      '.attachment-gallery__timeline-annotation[data-has-range="true"]',
    );
  });
  it('lays playback and zoom actions in a real footer so fit and cover measurement exclude it', () => {
    const markup = String(
      AttachmentGallery({
        images: [{ id: 'video', name: 'walkthrough.mp4', url: '/walkthrough.mp4' }],
        activeUrl: '/walkthrough.mp4',
      }),
    );
    const stageEnd = markup.indexOf('</div></div><footer class="attachment-gallery__footer">');
    expect(stageEnd).toBeGreaterThan(markup.indexOf('data-gallery-zoom-stage="true"'));
    expect(markup.indexOf('name="gallery-playhead"')).toBeGreaterThan(stageEnd);
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).toContainSource('grid-template-rows: auto minmax(0,1fr) auto');
    expect(css).not.toContain('position:fixed; z-index:2; right:20%');
  });
  it('keeps annotation notes in a persistent panel outside the media stage and footer', () => {
    const annotation: MediaAnnotation = {
      id: 'mark',
      x: 100,
      y: 100,
      width: 1000,
      height: 1000,
      text: 'Check **this**',
    };
    for (const selectedAnnotation of [undefined, 'mark']) {
      const markup = String(
        AttachmentGallery({ images, activeUrl: '/a.png', markup: true, annotations: [annotation], selectedAnnotation }),
      );
      const panel = markup.indexOf('<aside class="attachment-gallery__notes"');
      const footer = markup.indexOf('<footer class="attachment-gallery__footer">');
      expect(panel).toBeGreaterThan(markup.indexOf('data-gallery-zoom-stage="true"'));
      expect(panel).toBeLessThan(footer);
      expect(markup).toContain('aria-label="Annotations"');
      expect(markup).toContain('data-annotation-id="mark"');
      expect(markup).toContain('Check **this**');
      if (selectedAnnotation) {
        expect(markup.indexOf('aria-label="Annotation note"')).toBeLessThan(footer);
        expect(markup.indexOf('aria-label="Annotation 1 Note"')).toBeLessThan(footer);
      }
    }
    const css = readFileSync(new URL('./attachment-gallery.css', import.meta.url), 'utf8');
    expect(css).toContainSource(
      ".attachment-gallery__workspace[data-markup='true'] { grid-template-columns:minmax(0,1fr) clamp(remify(280px),28vw,remify(380px))",
    );
    expect(css).toContain('grid-template-rows: minmax(0, 1fr) min(remify(220px), 28dvh)');
  });
  it.each([
    [{ naturalWidth: 2000, naturalHeight: 1000, availableWidth: 1000, availableHeight: 800 }, [0.5, 0.8, 1]],
    [{ naturalWidth: 1000, naturalHeight: 1000, availableWidth: 2000, availableHeight: 1500 }, [1, 1.5, 2]],
    [{ naturalWidth: 400, naturalHeight: 800, availableWidth: 600, availableHeight: 400 }, [0.5, 1, 1.5]],
  ] as const)('orders natural, fit, and cover zoom stops for every geometry', (geometry, expected) => {
    expect(attachmentGalleryZoomStops(geometry).stops).toEqual(expected);
  });
  it('deduplicates equal stops and disables zoom when every scale is natural size', () => {
    expect(
      attachmentGalleryZoomModel({ naturalWidth: 800, naturalHeight: 600, availableWidth: 800, availableHeight: 600 }),
    ).toMatchObject({ stops: [1], scale: 1, canZoomOut: false, canZoomIn: false });
  });
  it('falls back safely for unmeasured geometry and retains the nearest stop after resize', () => {
    expect(
      attachmentGalleryZoomStops({ naturalWidth: 0, naturalHeight: 0, availableWidth: 0, availableHeight: 0 }),
    ).toEqual({ stops: [1], fit: 1 });
    expect(
      attachmentGalleryZoomModel(
        { naturalWidth: 2000, naturalHeight: 1000, availableWidth: 1200, availableHeight: 900 },
        0.79,
      ).scale,
    ).toBe(0.9);
  });
});
