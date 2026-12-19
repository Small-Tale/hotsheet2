import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';

import {
  guidanceBatchReviewSchema,
  guidanceBatchSourceSchema,
  guidanceBundledSectionSchema,
  guidanceChangeSchema,
  guidanceInterviewAdviceSchema,
  guidanceInterviewAnswerSchema,
  guidanceInterviewCandidateSchema,
  guidanceInterviewReviewSchema,
  guidanceOverviewSchema,
  guidanceRecommendationReportSchema,
  guidanceRecommendationSchema,
  guidanceReviewedPinSchema,
  guidanceRevisionSchema,
  guidanceRulePreviewSchema,
  guidanceRuleSchema,
  guidanceSkillSchema,
  guidanceSourceReviewSchema,
  guidanceSourceSchema,
  guidanceSourceUpdateSchema,
  rulesyncSourceUpdateSchema,
  rulesyncUpdateReportSchema,
} from './guidance-response-schema';
import { defined } from './test-defined';

interface ContractShape {
  required: string[];
  properties: Record<string, { items?: ContractShape }>;
}

const contract = parse(readFileSync(new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url), 'utf8')) as {
  components: { schemas: Record<string, ContractShape> };
};

describe('HS2-D3SXNB guidance response schemas', () => {
  it.each([
    { name: 'GuidanceOverview', schema: guidanceOverviewSchema },
    { name: 'GuidanceSource', schema: guidanceSourceSchema },
    { name: 'GuidanceRule', schema: guidanceRuleSchema },
    { name: 'GuidanceRuleRevision', schema: guidanceRevisionSchema },
    { name: 'GuidanceSkill', schema: guidanceSkillSchema },
    { name: 'GuidanceBundledSection', schema: guidanceBundledSectionSchema },
    { name: 'SourceUpdate', schema: guidanceSourceUpdateSchema },
    { name: 'SourceReview', schema: guidanceSourceReviewSchema },
    { name: 'GuidanceChange', schema: guidanceChangeSchema },
    { name: 'GuidanceBatchSourceRequest', schema: guidanceBatchSourceSchema },
    { name: 'GuidanceReviewedPin', schema: guidanceReviewedPinSchema },
    { name: 'GuidanceBatchReview', schema: guidanceBatchReviewSchema },
    { name: 'GuidanceRulePreview', schema: guidanceRulePreviewSchema },
    { name: 'Recommendation', schema: guidanceRecommendationSchema },
    { name: 'RecommendationReport', schema: guidanceRecommendationReportSchema },
    { name: 'InterviewAdvice', schema: guidanceInterviewAdviceSchema },
    { name: 'InterviewAnswer', schema: guidanceInterviewAnswerSchema },
    { name: 'InterviewCandidate', schema: guidanceInterviewCandidateSchema },
    { name: 'InterviewReview', schema: guidanceInterviewReviewSchema },
    { name: 'RulesyncSourceUpdate', schema: rulesyncSourceUpdateSchema },
    { name: 'RulesyncUpdateReport', schema: rulesyncUpdateReportSchema },
  ])('matches the OpenAPI $name properties and required fields', ({ name, schema }) => {
    const documented = defined(contract.components.schemas[name]);
    const required = Object.entries(schema.shape)
      .filter(([, field]) => !field.safeParse(undefined).success)
      .map(([key]) => key);
    expect(Object.keys(schema.shape).sort()).toEqual(Object.keys(documented.properties).sort());
    expect(required.sort()).toEqual([...documented.required].sort());
  });

  it('matches the OpenAPI fields required in each available source ref', () => {
    const documented = defined(defined(contract.components.schemas.SourceUpdate).properties.other_refs).items!;
    const schema = guidanceSourceUpdateSchema.shape.other_refs.element;
    const required = Object.entries(schema.shape)
      .filter(([, field]) => !field.safeParse(undefined).success)
      .map(([key]) => key);
    expect(Object.keys(schema.shape).sort()).toEqual(Object.keys(documented.properties).sort());
    expect(required.sort()).toEqual([...documented.required].sort());
  });
});
