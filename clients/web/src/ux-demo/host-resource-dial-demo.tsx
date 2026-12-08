import { CatalogExample, CatalogExampleStack } from '@kerfjs/ui/catalog';
import { Grid } from '@kerfjs/ui/grid';

import { HostResourceDial } from '../components/host-resource-dial';
import type { DemoModule } from './demo-module';

/** Fixed dial readings (HS2-5KN88Q): the Resources box's CPU and GPU dials and the GPU devices card's cells. */
export function HostResourceDialDemo() {
  return (
    <CatalogExampleStack>
      <CatalogExample
        label="Page Scale"
        note="A reading, a device dial with its model as hover title, and an unavailable reading."
        viewport={{ width: 'sidebar' }}
      >
        <Grid columns={3} gap="m">
          <HostResourceDial label="CPU" caption="CPU (10 core)" percent={42} scale="page" />
          <HostResourceDial label="GPU 1" device="NVIDIA GeForce RTX 4090" percent={87} scale="page" />
          <HostResourceDial label="GPU" percent={undefined} scale="page" />
        </Grid>
      </CatalogExample>
      <CatalogExample
        label="Compact Scale"
        note="The Project page's quarter-width card says N/A for an unavailable reading, with the full word as its title."
        viewport={{ width: 'sidebar' }}
      >
        <Grid columns={4} gap="2xs">
          <HostResourceDial label="CPU" percent={42} scale="compact" />
          <HostResourceDial label="GPU" percent={undefined} scale="compact" />
        </Grid>
      </CatalogExample>
      <CatalogExample
        label="Long Device Name"
        note="A long caption truncates inside its cell, with the full name as its title."
        viewport={{ width: 'sidebar' }}
      >
        <Grid columns={2} gap="m">
          <HostResourceDial
            label="Synthetic Discrete Graphics Accelerator With A Long Name"
            title="Synthetic Discrete Graphics Accelerator With A Long Name"
            percent={58}
            wrap="truncate"
            scale="page"
          />
          <HostResourceDial
            label="Intel UHD Graphics 630"
            title="Intel UHD Graphics 630"
            percent={12}
            wrap="truncate"
            scale="page"
          />
        </Grid>
      </CatalogExample>
    </CatalogExampleStack>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'host-resource-dial': { catalogExamples: true, Demo: HostResourceDialDemo },
  },
};
