import { CatalogExample } from '@kerfjs/ui/catalog';
import { ValueTable, ValueTableRow } from '@kerfjs/ui/value-table';

import type { DemoModule } from './demo-module';

export function ValueTableDemo() {
  return (
    <CatalogExample
      label="Metadata"
      note="Static metadata uses inset separators and aligned values."
      viewport={{ width: 'medium' }}
    >
      <ValueTable label="Example metadata">
        <ValueTableRow label="Version" value="0.1.0" />
        <ValueTableRow label="Build" value={<code>source-sha256:example</code>} />
        <ValueTableRow label="Protocol" value="1–1" />
      </ValueTable>
    </CatalogExample>
  );
}

/** The catalog entry this file renders (split from dialog-layout-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'value-table': { catalogExamples: true, Demo: ValueTableDemo } },
};
