import * as z from 'zod/v3';

const looseObject = <Shape extends z.ZodRawShape>(shape: Shape) => z.object(shape).passthrough();

const integration = z.enum(['serial', 'batch', 'ci-staged', 'pr-review']);
const preset = z.enum(['ticket-assured', 'steady-main', 'risk-guided', 'ci-first']);
const customLocalGate = z.enum(['full-local', 'targeted', 'risk-selected']);
const localGate = z.enum([...customLocalGate.options, 'best-effort']);
const budget = z.number().int().min(1).max(1_440);
const goal = z.number().int().min(1).max(10_080);

const circuitBreaker = looseObject({
  max_red_batches: z.number().int().min(1).max(100),
  max_red_minutes: goal,
});

const allowedIntegration = looseObject({
  strategy: z.enum(['batch', 'ci-staged', 'pr-review']),
  reason: z.string(),
  circuit_breaker: circuitBreaker.optional(),
  staging_branch: z.string().optional(),
});

export const integrationStrategyReportSchema = z.object({
  policy: looseObject({
    default: integration,
    allowed: z
      .array(allowedIntegration)
      .nullish()
      .transform((value) => value ?? []),
  }),
  registry: z.array(
    looseObject({
      name: integration,
      implemented: z.boolean(),
      ticket: z.string(),
      summary: z.string(),
    }),
  ),
  // Older servers did not return the revision used for conditional writes.
  revision: z.string().optional(),
});

const customDevelopmentStrategy = looseObject({
  integration,
  local_gate: customLocalGate,
  minimum_tier: z.enum(['T0', 'T1', 'T2']),
  budget_minutes: budget.optional(),
  browser: z.boolean(),
  platform: z.boolean(),
  perf: z.boolean(),
  test_plan_timing: z.enum(['before-work', 'before-handoff']),
  ci_gate: z.string().refine((value) => value === 'CI'),
  staging_branch: z.string().optional(),
  green_main_goal_minutes: goal.optional(),
  red_ci_recovery: z.enum(['attribute-and-retry', 'fallback-to-serial']),
  // HS2-RCKZSE: kept as the server wrote it; HS2-15VJSS adds its editor.
  release_train: looseObject({}).optional(),
});

export const developmentStrategyReportSchema = looseObject({
  policy: looseObject({
    // HS2-RCKZSE: version 3 holds a custom strategy's release train.
    version: z.number().refine((value) => value === 1 || value === 2 || value === 3),
    default: preset,
    green_main_goal_minutes: goal,
    best_effort_budget_minutes: budget.optional(),
    ci_first_circuit_breaker: circuitBreaker.optional(),
    default_custom: z.string().optional(),
    custom: z
      .record(z.string(), customDevelopmentStrategy)
      .nullish()
      .transform((value) => value ?? {}),
  }),
  effective: looseObject({
    preset: z.string(),
    source: z.enum(['unconfigured-project', 'project', 'session', 'ticket']),
    integration,
    local_gate: localGate,
    custom: customDevelopmentStrategy.optional(),
    require_green_main_sha: z.boolean(),
    attribute_red_ci_before_completion: z.boolean(),
    green_main_goal_minutes: goal.nullable().default(null),
    local_budget_minutes: budget.optional(),
    ci_first_circuit_breaker: circuitBreaker.optional(),
    push_without_receipt: z.boolean(),
  }),
  presets: z.array(preset),
});
