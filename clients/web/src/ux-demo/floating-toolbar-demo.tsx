import { CatalogExample } from '@kerfjs/ui/catalog';
import { FloatingToolbar } from '@kerfjs/ui/floating-toolbar';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { Minus, Plus } from 'lucide';

import type { DemoModule } from './demo-module';

export function FloatingToolbarDemo() {
  return (
    <CatalogExample
      label="Over Content"
      note="Floating controls remain available over scrolling content without joining the page toolbar."
      viewport={{
        width: 'full',
        minHeight: 'short',
        surface: 'lowered',
        tokens: { '--kui-color-neutral-fill-normal': 'var(--hs-floating-control-surface)' },
      }}
    >
      <FloatingToolbar label="Preview Zoom Controls" position="bottom-end">
        <ToolbarControlGroup>
          <button type="button" aria-label="Zoom Out">
            <LucideIcon icon={Minus} name="minus" />
          </button>
          <button type="button" aria-label="Zoom In">
            <LucideIcon icon={Plus} name="plus" />
          </button>
        </ToolbarControlGroup>
      </FloatingToolbar>
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'floating-toolbar': { catalogExamples: true, Demo: FloatingToolbarDemo },
  },
};
