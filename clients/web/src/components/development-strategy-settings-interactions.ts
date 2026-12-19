import type {
  CustomDevelopmentStrategy,
  DevelopmentPreset,
  DevelopmentStrategyPolicy,
  DevelopmentStrategyReport,
  IntegrationStrategy,
  IntegrationStrategyPolicy,
} from '../api';
import {
  newScheduleDraft,
  scheduleDraftFromView,
  type ScheduleFormDraft,
  scheduleInputFromDraft,
  withScheduleField,
} from '../command-schedule-form';
import type { Recurrence } from '../command-schedules';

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

/** The schedule fields' name prefix after `development-` (HS2-15VJSS). */
export const TRAIN_SCHEDULE_FIELD = 'train-schedule-';

/**
 * HS2-15VJSS: a ci-staged custom strategy's release train (HS2-RCKZSE) as the custom strategy dialog edits it. The
 * schedule is the command-schedule form's draft, so the dialog reuses the shared recurrence fields.
 */
export interface ReleaseTrainDraft {
  enabled: boolean;
  /** Scheduled departures; off, only a command sends the train. */
  scheduled: boolean;
  schedule: ScheduleFormDraft;
  /** The train as the server reported it, written back unchanged until a train field is edited. */
  saved?: NonNullable<CustomDevelopmentStrategy['release_train']>;
  edited: boolean;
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
  train: ReleaseTrainDraft;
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
  const fields = { ...profile };
  delete fields.release_train;
  return {
    ...fields,
    budget_minutes: profile.budget_minutes?.toString() ?? '',
    staging_branch: profile.staging_branch ?? '',
    green_main_goal_minutes: profile.green_main_goal_minutes?.toString() ?? '',
  };
}

/** A new release train's schedule: weekdays at 17:00 in the viewer's zone, as the docs' example. */
export function defaultTrainSchedule(now: Date = new Date()): ScheduleFormDraft {
  return {
    ...newScheduleDraft(now),
    scheduleType: 'repeating',
    repeats: 'weekly',
    weekdays: [1, 2, 3, 4, 5],
    time: '17:00',
    openedStart: '',
  };
}

interface TrainSchedule {
  time_zone: string;
  local_time: string;
  recurrence: Recurrence;
}

function trainSchedule(value: unknown): TrainSchedule | undefined {
  if (!value || typeof value !== 'object') return undefined;
  const item = value as Partial<TrainSchedule>;
  return typeof item.time_zone === 'string' &&
    typeof item.local_time === 'string' &&
    item.recurrence &&
    typeof item.recurrence === 'object' &&
    typeof item.recurrence.kind === 'string'
    ? (item as TrainSchedule)
    : undefined;
}

/** The release train draft of a strategy as the server reported it (HS2-15VJSS). */
export function releaseTrainDraft(train?: CustomDevelopmentStrategy['release_train']): ReleaseTrainDraft {
  const schedule = trainSchedule(train?.schedule);
  return {
    enabled: Boolean(train),
    scheduled: Boolean(schedule),
    schedule: schedule
      ? scheduleDraftFromView({
          schedule: {
            command_id: '',
            time_zone: schedule.time_zone,
            local_time: schedule.local_time,
            paused: false,
            recurrence: schedule.recurrence,
          },
          next_runs: [],
          history: [],
        })
      : defaultTrainSchedule(),
    ...(train ? { saved: train } : {}),
    edited: false,
  };
}

const LOCAL_TIME = /^(?:[01]\d|2[0-3]):[0-5]\d$/;

/**
 * The policy's `release_train` from the draft (HS2-15VJSS): `{}` for a command-only train, else its schedule. The
 * server validates the zone and recurrence too; these checks name the field a person must fix.
 */
export function releaseTrainFromDraft(
  train: ReleaseTrainDraft,
): NonNullable<CustomDevelopmentStrategy['release_train']> {
  if (!train.edited && train.saved) return train.saved;
  if (!train.scheduled) return {};
  const draft = train.schedule;
  if (!draft.timeZone.trim()) throw new Error('Choose a time zone for scheduled departures.');
  if (!LOCAL_TIME.test(draft.time.trim())) throw new Error('Departure time must be 24-hour HH:mm, such as 17:00.');
  if (draft.scheduleType === 'repeating' && draft.repeats === 'weekly' && draft.weekdays.length === 0)
    throw new Error('Choose at least one weekday for scheduled departures.');
  const input = scheduleInputFromDraft({ ...draft, time: draft.time.trim() });
  return { schedule: { time_zone: input.time_zone, local_time: input.local_time, recurrence: input.recurrence } };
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
    train: releaseTrainDraft(report.policy.custom[selection]?.release_train),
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
    train: releaseTrainDraft(policy.custom[selection]?.release_train),
  };
}

export function changeDevelopmentStrategyField(
  draft: DevelopmentStrategyDraft,
  field: string,
  value: string | boolean | string[],
): DevelopmentStrategyDraft {
  // HS2-15VJSS: the release train's two checkboxes and its shared recurrence fields.
  if (field === 'releaseTrain') return { ...draft, train: { ...draft.train, enabled: value === true, edited: true } };
  if (field === 'trainScheduled')
    return { ...draft, train: { ...draft.train, scheduled: value === true, edited: true } };
  if (field.startsWith(TRAIN_SCHEDULE_FIELD))
    return {
      ...draft,
      train: {
        ...draft.train,
        schedule: withScheduleField(draft.train.schedule, field.slice(TRAIN_SCHEDULE_FIELD.length), value),
        edited: true,
      },
    };
  if (Array.isArray(value)) return draft;
  if (field === 'selection') return { ...draft, selection: String(value) };
  if (field === 'name') return { ...draft, name: String(value) };
  if (field === 'greenGoal') return { ...draft, greenGoal: String(value) };
  if (field === 'bestEffortBudget') return { ...draft, bestEffortBudget: String(value) };
  if (field === 'allowReason') return { ...draft, allowReason: String(value) };
  if (!(field in draft.custom)) return draft;
  if (field === 'integration') {
    const integration = value as CustomDevelopmentStrategy['integration'];
    return {
      ...draft,
      custom: {
        ...draft.custom,
        integration,
        // HS2-SHA5NM: the server accepts one red-CI recovery per mode, so the choice follows it.
        red_ci_recovery: RED_CI_RECOVERY[integration],
        ...(integration === 'ci-staged' ? {} : { staging_branch: '' }),
      },
      // A release train needs ci-staged integration, so leaving it clears the train (HS2-15VJSS).
      ...(integration === 'ci-staged'
        ? {}
        : { train: { ...draft.train, enabled: false, scheduled: false, edited: true } }),
    };
  }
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
  // HS2-15VJSS: the dialog's train; an unedited train is written back exactly as it was read (HS2-RCKZSE).
  if (profile.integration === 'ci-staged' && draft.train.enabled)
    profile.release_train = releaseTrainFromDraft(draft.train);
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
  'pr-review': 'PR Review',
};

/**
 * The red-CI recovery each integration mode requires of a custom strategy, as the server validates it:
 * serial and pr-review attribute and retry; batch and ci-staged fall back to serial through their
 * circuit breaker (HS2-SHA5NM).
 */
export const RED_CI_RECOVERY: Record<IntegrationStrategy, CustomDevelopmentStrategy['red_ci_recovery']> = {
  serial: 'attribute-and-retry',
  batch: 'fallback-to-serial',
  'ci-staged': 'fallback-to-serial',
  'pr-review': 'attribute-and-retry',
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
