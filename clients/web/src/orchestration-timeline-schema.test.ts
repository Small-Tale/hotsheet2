import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';

import {
  orchestrationTargetLineSchema,
  orchestrationTargetLinesSchema,
  orchestrationTimelineSchema,
  timelineHomeOutageSchema,
  timelineItemSchema,
  timelineKickOffSchema,
  timelinePermissionSchema,
  timelinePlacementSchema,
  timelineRunSchema,
  timelineTargetSchema,
  timelineWaitsOnSchema,
  timelineWaveSchema,
} from './orchestration-timeline-schema';
import { defined } from './test-defined';

const contract = parse(readFileSync(new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url), 'utf8')) as {
  components: { schemas: Record<string, { required: string[]; properties: Record<string, unknown> }> };
};

describe('HS2-D3SXNB orchestration timeline schemas', () => {
  it.each([
    { name: 'OrchestrationTimeline', schema: orchestrationTimelineSchema },
    { name: 'OrchestrationTimelineTarget', schema: timelineTargetSchema },
    { name: 'OrchestrationTimelineWave', schema: timelineWaveSchema },
    { name: 'OrchestrationTimelineItem', schema: timelineItemSchema },
    { name: 'OrchestrationTimelineRun', schema: timelineRunSchema },
    { name: 'OrchestrationPermissionWait', schema: timelinePermissionSchema },
    { name: 'OrchestrationPlacementHint', schema: timelinePlacementSchema },
    { name: 'OrchestrationWaitsOn', schema: timelineWaitsOnSchema },
    { name: 'OrchestrationHomeOutage', schema: timelineHomeOutageSchema },
    { name: 'OrchestrationKickOff', schema: timelineKickOffSchema },
    { name: 'OrchestrationTargetLine', schema: orchestrationTargetLineSchema },
    { name: 'OrchestrationTargetLines', schema: orchestrationTargetLinesSchema },
  ])('matches the OpenAPI $name properties and required fields', ({ name, schema }) => {
    const documented = defined(contract.components.schemas[name]);
    const required = Object.entries(schema.shape)
      .filter(([, field]) => !field.safeParse(undefined).success)
      .map(([key]) => key);
    expect(Object.keys(schema.shape).sort()).toEqual(Object.keys(documented.properties).sort());
    expect(required.sort()).toEqual([...documented.required].sort());
  });
});
