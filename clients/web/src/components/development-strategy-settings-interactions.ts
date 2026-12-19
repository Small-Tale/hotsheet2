import type {
  CustomDevelopmentStrategy,
  DevelopmentPreset,
  DevelopmentStrategyPolicy,
  DevelopmentStrategyReport,
  IntegrationStrategy,
  IntegrationStrategyPolicy,
} from '../api';

export const NEW_CUSTOM = '__new_custom__';

/** The built-in presets, in the order the selector lists them (HS2-ZGS7JP adds CI First). */
export const BUILT_IN_PRESETS: readonly DevelopmentPreset[] = [
  'ticket-assured',
  'steady-main',
  'risk-guided',
  'ci-first',
];

function isBuiltIn(name: string): name is DevelopmentPreset {
  return (BUILT_IN_PRESETS as readonly string[]).includes(name);
}

export interface DevelopmentStrategyDraft {
  selection: string;
  name: string;
  greenGoal: string;
  /** CI First's best-effort local budget in minutes; blank keeps the 10-minute default. */
  bestEffortBudget: string;
  /** Why the project should allow the selection's integration mode when it is not allowed yet (HS2-N0KNHK). */
  allowReason: string;
  custom: {
    integration: CustomDevelopmentStrategy['integration'];
    local_gate: CustomDevelopmentStrategy['local_gate'];
    minimum_tier: CustomDevelopmentStrategy['minimum_tier'];
    budget_minutes: string;
    browser: boolean;
    platform: boolean;
    perf: boolean;
    test_plan_timing: CustomDevelopmentStrategy['test_plan_timing'];
    ci_gate: string;
    staging_branch: string;
    green_main_goal_minutes: string;
    red_ci_recovery: CustomDevelopmentStrategy['red_ci_recovery'];
  };
}

const DEFAULT_CUSTOM: CustomDevelopmentStrategy = {
  integration: 'serial',
  local_gate: 'targeted',
  minimum_tier: 'T1',
  browser: false,
  platform: false,
  perf: false,
  test_plan_timing: 'before-handoff',
  ci_gate: 'CI',
  red_ci_recovery: 'attribute-and-retry',
};

function customDraft(profile: CustomDevelopmentStrategy = DEFAULT_CUSTOM): DevelopmentStrategyDraft['custom'] {
  return {
    ...profile,
    budget_minutes: profile.budget_minutes?.toString() ?? '',
    staging_branch: profile.staging_branch ?? '',
    green_main_goal_minutes: profile.green_main_goal_minutes?.toString() ?? '',
  };
}

export function draftFromDevelopmentReport(report: DevelopmentStrategyReport): DevelopmentStrategyDraft {
  const selection = report.policy.default_custom ?? report.policy.default;
  return {
    selection,
    name: report.policy.default_custom ?? '',
    greenGoal: String(report.policy.green_main_goal_minutes),
    bestEffortBudget: report.policy.best_effort_budget_minutes?.toString() ?? '',
    allowReason: '',
    custom: customDraft(report.policy.custom[selection]),
  };
}

export function selectDevelopmentStrategy(
  draft: DevelopmentStrategyDraft,
  selection: string,
  policy: DevelopmentStrategyPolicy,
): DevelopmentStrategyDraft {
  return {
    ...draft,
    selection,
    name: selection === NEW_CUSTOM ? '' : policy.custom[selection] ? selection : draft.name,
    custom: customDraft(policy.custom[selection]),
  };
}

export function changeDevelopmentStrategyField(
  draft: DevelopmentStrategyDraft,
  field: string,
  value: string | boolean,
): DevelopmentStrategyDraft {
  if (field === 'selection') return { ...draft, selection: String(value) };
  if (field === 'name') return { ...draft, name: String(value) };
  if (field === 'greenGoal') return { ...draft, greenGoal: String(value) };
  if (field === 'bestEffortBudget') return { ...draft, bestEffortBudget: String(value) };
  if (field === 'allowReason') return { ...draft, allowReason: String(value) };
  if (!(field in draft.custom)) return draft;
  if (field === 'integration' && value !== 'ci-staged')
    return {
      ...draft,
      custom: { ...draft.custom, integration: value as CustomDevelopmentStrategy['integration'], staging_branch: '' },
    };
  return { ...draft, custom: { ...draft.custom, [field]: value } };
}

function optionalMinutes(value: string, label: string, max: number): number | undefined {
  if (!value.trim()) return undefined;
  const parsed = Number(value);
  if (!Number.isInteger(parsed) || parsed < 1 || parsed > max) throw new Error(`${label} must be 1–${max} minutes.`);
  return parsed;
}

export function policyFromDevelopmentDraft(
  existing: DevelopmentStrategyPolicy,
  draft: DevelopmentStrategyDraft,
): DevelopmentStrategyPolicy {
  const greenMain = optionalMinutes(draft.greenGoal, 'Green main goal', 10_080);
  if (greenMain === undefined) throw new Error('Green main goal is required.');
  const policy: DevelopmentStrategyPolicy = {
    ...existing,
    version: 2,
    green_main_goal_minutes: greenMain,
    custom: { ...existing.custom },
  };
  const bestEffortBudget = optionalMinutes(draft.bestEffortBudget, 'Best-effort local budget', 1_440);
  if (bestEffortBudget === undefined) delete policy.best_effort_budget_minutes;
  else policy.best_effort_budget_minutes = bestEffortBudget;
  if (isBuiltIn(draft.selection)) {
    policy.default = draft.selection;
    delete policy.default_custom;
    return withPolicyVersion(policy);
  }
  const name = (draft.selection === NEW_CUSTOM ? draft.name : draft.selection).trim();
  if (!/^[a-z](?:[a-z0-9]|-(?!-))*$/.test(name) || name.endsWith('-') || name.length > 40)
    throw new Error('Custom strategy name must be 1–40 characters of lowercase kebab-case.');
  if (isBuiltIn(name)) throw new Error('Choose a distinct custom strategy name.');
  const profile: CustomDevelopmentStrategy = {
    integration: draft.custom.integration,
    local_gate: draft.custom.local_gate,
    minimum_tier: draft.custom.minimum_tier,
    browser: draft.custom.browser,
    platform: draft.custom.platform,
    perf: draft.custom.perf,
    test_plan_timing: draft.custom.test_plan_timing,
    ci_gate: draft.custom.ci_gate,
    red_ci_recovery: draft.custom.red_ci_recovery,
  };
  const budget = optionalMinutes(draft.custom.budget_minutes, 'Local budget', 1_440);
  if (budget !== undefined) profile.budget_minutes = budget;
  const customGoal = optionalMinutes(draft.custom.green_main_goal_minutes, 'Custom green main goal', 10_080);
  if (customGoal !== undefined) profile.green_main_goal_minutes = customGoal;
  if (draft.custom.staging_branch.trim()) profile.staging_branch = draft.custom.staging_branch.trim();
  // HS2-RCKZSE: this editor has no train controls yet (HS2-15VJSS), so an edit keeps the
  // strategy's existing release train while it stays ci-staged.
  const train = existing.custom[name]?.release_train;
  if (train && profile.integration === 'ci-staged') profile.release_train = train;
  policy.custom[name] = profile;
  policy.default_custom = name;
  return withPolicyVersion(policy);
}

/** The lowest version that holds the policy: 3 once a custom strategy has a release train (HS2-RCKZSE). */
function withPolicyVersion(policy: DevelopmentStrategyPolicy): DevelopmentStrategyPolicy {
  const train = Object.values(policy.custom).some((profile) => profile?.release_train);
  return { ...policy, version: train ? 3 : 2 };
}

/** The integration mode each built-in preset runs (docs/34-development-strategies.md). */
const PRESET_INTEGRATION: Record<DevelopmentPreset, IntegrationStrategy> = {
  'ticket-assured': 'serial',
  'steady-main': 'ci-staged',
  'risk-guided': 'ci-staged',
  'ci-first': 'serial',
};

/** User-facing names of the integration modes, as the custom strategy's Integration select shows them. */
export const INTEGRATION_LABELS: Record<IntegrationStrategy, string> = {
  serial: 'Serial',
  batch: 'Batch',
  'ci-staged': 'CI Staged',
};

/** The integration mode the draft's selection runs: a preset's fixed mode or the custom profile's (HS2-N0KNHK). */
export function requiredIntegration(draft: DevelopmentStrategyDraft): IntegrationStrategy {
  return isBuiltIn(draft.selection) ? PRESET_INTEGRATION[draft.selection] : draft.custom.integration;
}

/** Whether the project's integration policy already allows `strategy`; serial always is. */
export function integrationAllowed(policy: IntegrationStrategyPolicy, strategy: IntegrationStrategy): boolean {
  return strategy === 'serial' || policy.allowed.some((entry) => entry.strategy === strategy);
}

/** The trimmed allowance reason; the shared policy requires 1-500 characters (HS2-NEY1QH). */
export function allowanceReason(reason: string): string {
  const trimmed = reason.trim();
  if (!trimmed) throw new Error('Give a reason for allowing this integration mode.');
  if (trimmed.length > 500) throw new Error('The reason must be 500 characters or fewer.');
  return trimmed;
}

/**
 * The integration policy with `strategy` allowed for `reason`, as the headless strategy-allow command
 * records it: the default and every other entry stay as they are, and the new entry takes the server
 * defaults for its staging branch and circuit breaker (HS2-N0KNHK). An already allowed strategy returns
 * the policy unchanged.
 */
export function allowIntegration(
  policy: IntegrationStrategyPolicy,
  strategy: Exclude<IntegrationStrategy, 'serial'>,
  reason: string,
): IntegrationStrategyPolicy {
  if (integrationAllowed(policy, strategy)) return policy;
  return { ...policy, allowed: [...policy.allowed, { strategy, reason: allowanceReason(reason) }] };
}
