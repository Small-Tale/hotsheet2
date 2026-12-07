import { CatalogExample } from '@kerfjs/ui/catalog';

import { MarkdownPreview, type MarkdownPreviewProps } from '../components/markdown-preview';
import { ToneSurface, type ToneSurfaceKind } from './components/tone-surface';
import type { DemoModule } from './demo-module';

const PREVIEW_DEMO_SOURCE =
  'The **shared row** keeps metadata readable. See the [component notes](/ux-demo?component=note-card).\n\n- Block rhythm follows the density.\n- Inline `code` keeps its chip.';
// The fragment carries the attachment path, so the preview renders its attachment-image button while
// the demo still loads a real public asset.
const PREVIEW_DEMO_IMAGE =
  '![Wide layout](/ux-gallery-preview.svg#/tickets/HS2-DEMO/attachments/by-name/wide-layout.svg)';

interface PreviewVariant {
  label: string;
  surface?: ToneSurfaceKind;
  source?: string;
  props: Partial<Pick<MarkdownPreviewProps, 'tone' | 'size' | 'density' | 'media' | 'format'>>;
}

/** Every public MarkdownPreview presentation variant, each on the surface it is designed for. */
export const PREVIEW_VARIANTS: readonly PreviewVariant[] = [
  { label: 'Default', props: {} },
  { label: 'tone="inherit" (muted container)', surface: 'muted', props: { tone: 'inherit' } },
  { label: 'tone="inverse" (brand fill)', surface: 'accent', props: { tone: 'inverse' } },
  { label: 'size="small"', props: { size: 'small' } },
  { label: 'size="inherit"', surface: 'muted', props: { size: 'inherit' } },
  { label: 'density="compact"', props: { density: 'compact' } },
  { label: 'density="flush"', props: { density: 'flush' } },
  { label: 'media="full"', source: PREVIEW_DEMO_IMAGE, props: {} },
  { label: 'media="thumbnail"', source: PREVIEW_DEMO_IMAGE, props: { media: 'thumbnail' } },
  {
    label: 'format="plain" (blocked reason)',
    source: 'Waits on HS2-DEMO01 and @beta-02/HS2-REMOTE1; *stars* stay literal.\nA second line keeps its break.',
    props: { format: 'plain', density: 'flush' },
  },
  { label: 'Empty', source: '', props: {} },
];

export function MarkdownPreviewDemo() {
  return (
    <>
      {PREVIEW_VARIANTS.map((variant) => (
        <CatalogExample label={variant.label}>
          <ToneSurface surface={variant.surface}>
            <MarkdownPreview source={variant.source ?? PREVIEW_DEMO_SOURCE} {...variant.props} />
          </ToneSurface>
        </CatalogExample>
      ))}
    </>
  );
}

/**
 * The catalog entry this file renders, split from content-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'markdown-preview': { catalogExamples: true, Demo: MarkdownPreviewDemo },
  },
};
