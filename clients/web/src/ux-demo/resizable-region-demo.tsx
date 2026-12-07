import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ResizableRegion } from '@kerfjs/ui/resizable-region';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import { PanelLeftClose, PanelLeftOpen } from 'lucide';

import { resizeDemoCollapsed, resizeDemoHeight, resizeDemoWidth } from './app-shell-demo';
import { type DemoModule } from './demo-module';

export function ResizableRegionDemo() {
  const tokens = { '--kui-resizable-region-background': 'var(--wa-color-neutral-fill-quiet)' };
  const panel = (title: string, size: number) => (
    <List fill hAlign="center" vAlign="middle" gap="xs">
      <Text variant="span">
        <strong>{title}</strong>
      </Text>
      <Text variant="span" size="compact" tone="quiet">{`${size}px`}</Text>
    </List>
  );
  const remainder = (copy: string) => (
    <Row flex hAlign="center" vAlign="middle">
      <Text variant="span" tone="quiet">
        {copy}
      </Text>
    </Row>
  );
  return (
    <>
      <CatalogExample
        label="Horizontal, Collapsible"
        note="Drag either handle or use arrow keys while it is focused."
        align="inline-control"
      >
        <Button
          emphasis="secondary"
          action={'toggle-resizable-collapse'}
          icon={
            <LucideIcon
              size="s"
              icon={resizeDemoCollapsed.value ? PanelLeftOpen : PanelLeftClose}
              name={resizeDemoCollapsed.value ? 'panel-left-open' : 'panel-left-close'}
            />
          }
        >
          {resizeDemoCollapsed.value ? 'Restore horizontal region' : 'Collapse horizontal region'}
        </Button>
      </CatalogExample>
      <CatalogExample
        viewport={{ width: 'full', height: 'short', layout: 'flex', frame: 'solid', overflow: 'hidden', tokens }}
      >
        <ResizableRegion
          id="resize-demo-horizontal"
          label="Example Sidebar"
          size={resizeDemoWidth.value}
          min={250}
          max={420}
          collapsed={resizeDemoCollapsed.value}
        >
          {panel('Horizontal region', resizeDemoWidth.value)}
        </ResizableRegion>
        {remainder('Remaining workspace')}
      </CatalogExample>
      <CatalogExample
        label="Vertical"
        viewport={{ width: 'full', height: 'tall', layout: 'flex-column', frame: 'solid', overflow: 'hidden', tokens }}
      >
        <ResizableRegion
          id="resize-demo-vertical"
          label="Example Drawer"
          size={resizeDemoHeight.value}
          min={120}
          max={260}
          axis="vertical"
        >
          {panel('Vertical region', resizeDemoHeight.value)}
        </ResizableRegion>
        {remainder('Remaining height')}
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from app-shell-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'resizable-region': { catalogExamples: true, stackWidth: 'full', Demo: ResizableRegionDemo },
  },
};
