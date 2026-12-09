import { CatalogExample, CatalogExampleStack } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';

import { StableValue } from '../components/stable-value';
import { BYTE_RATE_TEMPLATE, OPERATION_RATE_TEMPLATE } from '../host-hardware-readings';
import type { DemoModule } from './demo-module';

/** Fixed readings (HS2-KJH8H0): short, template-length and wider-than-template values hold one slot width. */
export function StableValueDemo() {
  return (
    <CatalogExampleStack>
      <CatalogExample
        label="Transfer Rates"
        note="Each value right-aligns in a slot at least as wide as 888.8 MB/s; the right edges line up."
        viewport={{ width: 'sidebar' }}
      >
        <List gap="2xs">
          <StableValue value="<0.1 MB/s" template={BYTE_RATE_TEMPLATE} />
          <StableValue value="1 MB/s" template={BYTE_RATE_TEMPLATE} />
          <StableValue value="36.1 MB/s" template={BYTE_RATE_TEMPLATE} />
          <StableValue value="888.8 MB/s" template={BYTE_RATE_TEMPLATE} />
          <StableValue value="2.5 GB/s" template={BYTE_RATE_TEMPLATE} />
        </List>
      </CatalogExample>
      <CatalogExample
        label="Operation Rates"
        note="A quiet ops/s value; a value wider than the template still shows whole."
        viewport={{ width: 'sidebar' }}
      >
        <List gap="2xs">
          <StableValue value="9 ops/s" template={OPERATION_RATE_TEMPLATE} tone="quiet" />
          <StableValue value="55.3 ops/s" template={OPERATION_RATE_TEMPLATE} tone="quiet" />
          <StableValue value="12,345 ops/s" template={OPERATION_RATE_TEMPLATE} tone="quiet" />
        </List>
      </CatalogExample>
      <CatalogExample
        label="Start Aligned"
        note="Beside an icon or label, the value starts at the slot's leading edge."
        viewport={{ width: 'sidebar' }}
      >
        <List gap="2xs">
          <StableValue value="0.8 MB/s" template={BYTE_RATE_TEMPLATE} align="start" />
          <StableValue value="120.4 MB/s" template={BYTE_RATE_TEMPLATE} align="start" />
        </List>
      </CatalogExample>
    </CatalogExampleStack>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'stable-value': { catalogExamples: true, Demo: StableValueDemo },
  },
};
