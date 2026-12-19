import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';

import {
  hostHealthConfiguredThresholdSchema,
  hostHealthCpuHistorySchema,
  hostHealthCpuSchema,
  hostHealthDiskSchema,
  hostHealthDiskVolumeSchema,
  hostHealthMemorySchema,
  hostHealthNetworkSchema,
  hostHealthPowerSchema,
  hostHealthSnapshotSchema,
  hostHealthThermalSchema,
  hostHealthThresholdsSchema,
  hostHealthThresholdValuesSchema,
} from './host-health-response-schema';
import { defined } from './test-defined';

const contract = parse(readFileSync(new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url), 'utf8')) as {
  components: { schemas: Record<string, { required?: string[]; properties: Record<string, unknown> }> };
};

describe('HS2-D3SXNB host health response schemas', () => {
  it.each([
    { name: 'HostHealthSnapshot', schema: hostHealthSnapshotSchema },
    { name: 'HostHealthDisk', schema: hostHealthDiskSchema },
    { name: 'HostHealthDiskVolume', schema: hostHealthDiskVolumeSchema },
    { name: 'HostHealthMemory', schema: hostHealthMemorySchema },
    { name: 'HostHealthCpu', schema: hostHealthCpuSchema },
    { name: 'HostHealthCpuHistory', schema: hostHealthCpuHistorySchema },
    { name: 'HostHealthPower', schema: hostHealthPowerSchema },
    { name: 'HostHealthNetwork', schema: hostHealthNetworkSchema },
    { name: 'HostHealthThermal', schema: hostHealthThermalSchema },
    { name: 'HostHealthThresholds', schema: hostHealthThresholdValuesSchema },
    { name: 'ConfiguredHostHealthThresholds', schema: hostHealthConfiguredThresholdSchema },
    { name: 'HostHealthThresholdsView', schema: hostHealthThresholdsSchema },
  ])('matches the OpenAPI $name properties and required fields', ({ name, schema }) => {
    const documented = defined(contract.components.schemas[name]);
    const required = Object.entries(schema.shape)
      .filter(([, field]) => !field.safeParse(undefined).success)
      .map(([key]) => key);
    expect(Object.keys(schema.shape).sort()).toEqual(Object.keys(documented.properties).sort());
    expect(required.sort()).toEqual([...(documented.required ?? [])].sort());
  });
});
