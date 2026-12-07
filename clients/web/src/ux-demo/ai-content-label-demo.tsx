import { CatalogExample } from '@kerfjs/ui/catalog';

import { AIContentLabel } from '../components/ai-content-label';
import { ToneSurface } from './components/tone-surface';
import type { DemoModule } from './demo-module';

export function AIContentLabelDemo() {
  return (
    <>
      <CatalogExample label="Default (Quiet)" align="glyph">
        <AIContentLabel tool="Claude" />
      </CatalogExample>
      <CatalogExample label="mayContainErrors" align="glyph">
        <AIContentLabel mayContainErrors />
      </CatalogExample>
      <CatalogExample label="With Feedback" align="glyph">
        <AIContentLabel tool="Codex" feedbackTarget="demo:label" />
      </CatalogExample>
      <CatalogExample label='tone="inherit" (Heading Color)'>
        <ToneSurface surface="heading">
          <AIContentLabel tool="Codex" tone="inherit" feedbackTarget="demo:inherit" />
        </ToneSurface>
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from content-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ai-content-label': { catalogExamples: true, Demo: AIContentLabelDemo },
  },
};
