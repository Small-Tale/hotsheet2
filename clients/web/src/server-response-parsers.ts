import type {
  AdvisoryClaimStatus,
  AiCommandRun,
  AiToolDefaults,
  AiToolDescriptor,
  AnnouncerAiSettings,
  AttachmentNameRepairResult,
  AttachmentRepairBlob,
  AttachmentRepairPlan,
  AttachmentRepairResponse,
  AutomationBuiltInRule,
  AutomationBuiltIns,
  AutomationRule,
  AutomationRules,
  CalibrationReport,
  Checkout,
  CheckoutActivityEvent,
  CheckoutAnalytics,
  CheckoutTicketPage,
  CheckoutTicketRowsPage,
  ClientNotification,
  CodeReview,
  CodeReviewCommit,
  CommandDefinition,
  CommandExecution,
  CommandRun,
  CompactionPlan,
  CompactionResult,
  CorruptTicket,
  CustomView,
  DevelopmentStrategyReport,
  DriveContextUsage,
  DriveProviderUsage,
  DuplicateBacklinkResponse,
  FeedbackDelivery,
  FollowUpEvidence,
  FullTicket,
  GitHubAuthStart,
  GitHubAuthStatus,
  GitHubRepositoryAccess,
  GuidanceBatchReview,
  GuidanceInterviewReview,
  GuidanceOverview,
  GuidanceRecommendationReport,
  GuidanceRulePreview,
  GuidanceSourceReview,
  GuidanceSourceUpdate,
  HostedOrchestrationProjectChoice,
  IntegrationStrategyReport,
  JobFeedEntry,
  JobFeedPage,
  JobsPage,
  JobStep,
  JobView,
  LaunchOutcome,
  LiveHistoryList,
  LiveStateList,
  LiveStoreState,
  LiveTokenTotal,
  MessageConnectionReceipt,
  MilestoneCommit,
  MilestoneCommitPage,
  MilestoneListing,
  MilestoneSearchListing,
  MilestoneSearchSummary,
  MilestoneSettingsListing,
  MilestoneSummary,
  MilestoneWrite,
  NoteActor,
  NoteDoctorReport,
  NotificationChannel,
  NotificationChannelRemoval,
  NotificationConfig,
  NotificationDelivery,
  NotificationProjectTiming,
  NotificationQuietHours,
  NotificationRule,
  NotificationRuleFilter,
  NotifierDescriptor,
  NotifierList,
  NotifierSettingField,
  OrchestrationAdmission,
  OrchestrationAutomaticSet,
  OrchestrationBinding,
  OrchestrationCapabilities,
  OrchestrationCapacity,
  OrchestrationInspection,
  OrchestrationLink,
  OrchestrationManifest,
  OrchestrationPolicyView,
  OrchestrationProjectView,
  OrchestrationResolution,
  OrchestrationSession,
  OrchestrationSitesView,
  OrchestrationSiteView,
  OrchestrationTargetDeclaration,
  OrchestrationToolCapacity,
  OrchestrationToolCapacityRow,
  PermissionRequest,
  PhaseDistribution,
  PhaseReport,
  PhaseStats,
  PollResponse,
  ProjectTicketRef,
  ProjectTypeView,
  ProviderAccount,
  ProviderConnection,
  ProviderDescriptor,
  ProviderOutboxOperation,
  ProviderQueueObservation,
  QueuedProviderResult,
  RemoteFreshness,
  RemovedOrchestrationProject,
  RepositoryFile,
  RepositoryPage,
  RepositorySizeEntry,
  RepositorySizeReport,
  RepositoryStatus,
  RulesyncUpdateReport,
  SettingProvenance,
  SettingScope,
  SourceDetach,
  SystemsMachineCapacity,
  TerminalContinueSeed,
  TerminalInfo,
  TerminalLimits,
  TerminalName,
  TerminalRead,
  TerminalSettings,
  Ticket,
  TicketCreationSettings,
  TicketRow,
  TicketStoreSyncHealth,
  TicketStoreSyncReport,
  TicketUsage,
  TimeZoneSettings,
  ToolConnection,
  ToolSession,
  TransferOutcome,
  TrashEmptyResult,
  TrashPurgePreview,
  TrashSettings,
  TtsVoice,
} from './api';
import { checkoutReplySchema, checkoutSchema, type CurrentCheckout } from './checkout-response-schema';
import { checkoutTicketCountsSchema } from './checkout-ticket-counts-schema';
import {
  type ClaimBackendChange,
  claimBackendChangeSchema,
  type ClaimBackendList,
  claimBackendListSchema,
  type ClaimBackendTestReport,
  claimBackendTestReportSchema,
  type ClaimBackendWriteResult,
  claimBackendWriteResultSchema,
} from './claim-backends-response-schema';
import { isCommandDeliveryFailure } from './command-schedules';
import type { CompatibilityRange, ServerCompatibility } from './compatibility';
import {
  guidanceBatchReviewSchema,
  guidanceInterviewReviewSchema,
  guidanceOverviewReplySchema,
  guidanceRecommendationReportSchema,
  guidanceRulePreviewSchema,
  guidanceSourceReviewSchema,
  guidanceSourceUpdateSchema,
  rulesyncUpdateReportSchema,
} from './guidance-response-schema';
import { isRecord } from './json-value';
import { parseLaunchOutcome } from './launch-fallback';
import type { PermissionAutomation, PermissionRule, PermissionSecretSuggestion } from './permission-notifications';
import {
  type RemoteChangeChange,
  remoteChangeChangeSchema,
  type RemoteChangeList,
  remoteChangeListSchema,
  type RemoteChangeTestReport,
  remoteChangeTestReportSchema,
} from './remote-change-response-schema';
import { developmentStrategyReportSchema, integrationStrategyReportSchema } from './strategy-response-schema';
import { parseContinueSeed } from './terminal-continue-seed';
import { type ProjectedTicketRow, ticketRowReplySchema, ticketRowResponseSchema } from './ticket-row-response-schema';

/**
 * Response parsers for successful Hot Sheet server bodies (HS2-34P6XY). `Api` and the
 * project bridge's `serverRequest` read a 2xx body as `unknown` and pass it through one of
 * these before callers see it, so a body in an unexpected shape fails at the boundary with
 * a {@link ServerResponseShapeError} instead of at a later property access. Parsers check
 * every field callers rely on and keep the rest of the object as the server sent it.
 */

export type ResponseParser<T> = (value: unknown) => T;

/** A 2xx body that did not have the documented shape for its endpoint. */
export class ServerResponseShapeError extends Error {
  constructor(readonly what: string) {
    super(`The server returned an invalid ${what} response.`);
    this.name = 'ServerResponseShapeError';
  }
}

function invalid(what: string): never {
  throw new ServerResponseShapeError(what);
}

function record(value: unknown, what: string): Record<string, unknown> {
  return isRecord(value) ? value : invalid(what);
}

function requiredString(value: Record<string, unknown>, key: string, what: string): string {
  const field = value[key];
  return typeof field === 'string' ? field : invalid(what);
}

function optionalOf(
  value: Record<string, unknown>,
  key: string,
  what: string,
  check: (field: unknown) => boolean,
  nullable = false,
) {
  const field = value[key];
  if (field === undefined || (nullable && field === null)) return;
  if (!check(field)) invalid(what);
}

const isString = (field: unknown) => typeof field === 'string';
const isBoolean = (field: unknown) => typeof field === 'boolean';
const isStringArray = (field: unknown) => Array.isArray(field) && field.every(isString);

function list<T>(value: unknown, what: string, item: (entry: unknown) => T): T[] {
  return Array.isArray(value) ? value.map(item) : invalid(what);
}

/** A body the caller ignores (`DELETE`, `POST` acknowledgements): any value is accepted. */
export const ignoreBody: ResponseParser<undefined> = () => undefined;

export const parseStringList: ResponseParser<string[]> = (value) =>
  isStringArray(value) ? value : invalid('string list');

/** The shared integration-strategy policy and registry (HS2-NEY1QH, HS2-N0KNHK). */
export const parseIntegrationStrategyReport: ResponseParser<IntegrationStrategyReport> = (value) => {
  const parsed = integrationStrategyReportSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('integration strategies');
};

/** Project Settings › Claim backends (HS2-VXGJTD): configurations and bindings by scope. */
export const parseClaimBackendList: ResponseParser<ClaimBackendList> = (value) => {
  const parsed = claimBackendListSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('claim backends');
};
export const parseClaimBackendTestReport: ResponseParser<ClaimBackendTestReport> = (value) => {
  const parsed = claimBackendTestReportSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('claim backend test');
};
export const parseClaimBackendChange: ResponseParser<ClaimBackendChange> = (value) => {
  const parsed = claimBackendChangeSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('claim backend change');
};
export const parseClaimBackendWriteResult: ResponseParser<ClaimBackendWriteResult> = (value) => {
  const parsed = claimBackendWriteResultSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('claim backend');
};

/** Project Settings › Remote changes (HS2-9DHKTF): connections, bindings, sources and health. */
export const parseRemoteChangeList: ResponseParser<RemoteChangeList> = (value) => {
  const parsed = remoteChangeListSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('remote-change settings');
};
export const parseRemoteChangeTestReport: ResponseParser<RemoteChangeTestReport> = (value) => {
  const parsed = remoteChangeTestReportSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('remote-change test');
};
export const parseRemoteChangeChange: ResponseParser<RemoteChangeChange> = (value) => {
  const parsed = remoteChangeChangeSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('remote-change change');
};

/** Shared development policy with resolved provenance (HS2-NBDXPW). */
export const parseDevelopmentStrategyReport: ResponseParser<DevelopmentStrategyReport> = (value) => {
  const parsed = developmentStrategyReportSchema.safeParse(value);
  return parsed.success ? parsed.data : invalid('development strategy');
};

export const parseGuidanceOverview: ResponseParser<GuidanceOverview> = (value) => {
  if (!guidanceOverviewReplySchema.safeParse(value).success) invalid('guidance');
  return value as GuidanceOverview;
};

export const parseGuidanceBatchReview: ResponseParser<GuidanceBatchReview> = (value) => {
  if (!guidanceBatchReviewSchema.safeParse(value).success) invalid('guidance batch review');
  const { requests, pins } = value as GuidanceBatchReview;
  return { requests, pins };
};

export const parseGuidanceRulePreview: ResponseParser<GuidanceRulePreview> = (value) => {
  if (!guidanceRulePreviewSchema.safeParse(value).success) invalid('guidance rule preview');
  return value as GuidanceRulePreview;
};

export const parseGuidanceRecommendationReport: ResponseParser<GuidanceRecommendationReport> = (value) => {
  if (!guidanceRecommendationReportSchema.safeParse(value).success) invalid('guidance recommendations');
  return value as GuidanceRecommendationReport;
};

export const parseGuidanceInterviewReview: ResponseParser<GuidanceInterviewReview> = (value) => {
  if (!guidanceInterviewReviewSchema.safeParse(value).success) invalid('guidance interview');
  return value as GuidanceInterviewReview;
};

const parseGuidanceSourceUpdate: ResponseParser<GuidanceSourceUpdate> = (value) => {
  if (!guidanceSourceUpdateSchema.safeParse(value).success) invalid('guidance source update');
  return value as GuidanceSourceUpdate;
};

export const parseGuidanceSourceUpdates: ResponseParser<GuidanceSourceUpdate[]> = (value) =>
  list(value, 'guidance source updates', parseGuidanceSourceUpdate);

export const parseGuidanceSourceReview: ResponseParser<GuidanceSourceReview> = (value) => {
  const result = guidanceSourceReviewSchema.safeParse(value);
  if (!result.success) {
    invalid(result.error.issues[0]?.path[0] === 'update' ? 'guidance source update' : 'guidance source review');
  }
  const { update, changes } = value as GuidanceSourceReview;
  return { update, changes };
};

export const parseRulesyncUpdateReport: ResponseParser<RulesyncUpdateReport | null> = (value) => {
  if (value === null) return null;
  if (!rulesyncUpdateReportSchema.safeParse(value).success) invalid('Rulesync update status');
  return value as RulesyncUpdateReport;
};

function isRange(field: unknown): field is CompatibilityRange {
  return isRecord(field) && typeof field.min === 'number' && typeof field.max === 'number';
}

/** `GET /compatibility`. */
export const parseServerCompatibility: ResponseParser<ServerCompatibility> = (value) => {
  const what = 'compatibility',
    body = record(value, what);
  requiredString(body, 'generation', what);
  optionalOf(body, 'application_version', what, isString);
  optionalOf(body, 'build_revision', what, isString, true);
  optionalOf(body, 'source_revision', what, isString, true);
  optionalOf(body, 'source_stale', what, isBoolean);
  optionalOf(body, 'protocol', what, isRange);
  optionalOf(body, 'store_schema', what, isRange);
  optionalOf(body, 'started_at', what, isString, true);
  optionalOf(body, 'launcher', what, isString, true);
  optionalOf(
    body,
    'capabilities',
    what,
    (field) =>
      isRecord(field) &&
      [field.lifecycle_restart, field.lifecycle_quiescence].every((flag) => flag === undefined || isBoolean(flag)),
  );
  return body as unknown as ServerCompatibility;
};

/** A checkout (`GET /checkouts` entries, source and default-source updates). */
export const parseCheckout: ResponseParser<Checkout> = (value) => {
  const result = checkoutReplySchema.safeParse(value);
  if (!result.success) {
    const [field, index] = result.error.issues[0]?.path ?? [];
    invalid(field === 'sources' && typeof index === 'number' ? 'checkout source' : 'checkout');
  }
  return value as Checkout;
};

export const parseCheckouts: ResponseParser<Checkout[]> = (value) => list(value, 'checkout list', parseCheckout);

/** `POST /projects/open`: the opened checkout with its (possibly empty) ticket sources. */
export interface OpenedCheckout {
  checkout: CurrentCheckout;
}
export const parseOpenedCheckout: ResponseParser<OpenedCheckout> = (value) => {
  const what = 'project open';
  if (!checkoutSchema.safeParse(record(value, what).checkout).success) invalid(what);
  return value as OpenedCheckout;
};

/** `POST /projects/follow-relocation` (HS2-86ES0B): the relocated checkout, or `null`. */
export const parseFollowedRelocation: ResponseParser<{ root: string } | undefined> = (value) => {
  const what = 'project relocation',
    body = record(value, what);
  if (body.checkout === null) return undefined;
  const checkout = record(body.checkout, what);
  requiredString(checkout, 'root', what);
  return { root: checkout.root as string };
};

/** `GET /checkouts/{id}/corrupt-tickets` reduced to the paths the bridge authorizes reveals for. */
export const parseCorruptTicketPaths: ResponseParser<Array<{ path: string }>> = (value) =>
  list(value, 'corrupt ticket list', (entry) => {
    const body = record(entry, 'corrupt ticket');
    requiredString(body, 'path', 'corrupt ticket');
    return body as { path: string };
  });

/** `POST /accounts/{id}/identity`. */
export const parseAccountIdentity: ResponseParser<{ identity: string }> = (value) => {
  const body = record(value, 'account identity');
  requiredString(body, 'identity', 'account identity');
  return body as { identity: string };
};

/** `POST /checkouts/{id}/trash/empty`; provider tickets kept in Trash are listed, never counted (GH-5). */
export const parseTrashPurge: ResponseParser<TrashEmptyResult> = (value) => {
  const body = record(value, 'trash purge');
  if (typeof body.purged !== 'number' || !isStringArray(body.tickets)) invalid('trash purge');
  const entries = (field: string, keys: readonly string[]) => {
    const list = body[field];
    if (list === undefined) return;
    if (
      !Array.isArray(list) ||
      !list.every(
        (entry) =>
          typeof entry === 'object' &&
          entry !== null &&
          keys.every((key) => typeof (entry as Record<string, unknown>)[key] === 'string'),
      )
    )
      invalid('trash purge');
  };
  entries('retained', ['qualified_id', 'slug', 'message']);
  entries('unavailable', ['connection_id', 'message']);
  return body as unknown as TrashEmptyResult;
};

/** One group a project's tickets store (HS2-9KZSD4): its stored value, display name, and flags. */
export interface CheckoutGroupSummary {
  /** The value member tickets store: a group id, or a legacy group's stored name. */
  id: string;
  /** The display name; an id without a registry entry reads `Group <id>`. */
  name: string;
  count: number;
  /** The id has a registry entry here. */
  named: boolean;
  /** An unmigrated name value. */
  legacy: boolean;
  /** Another listed named group has the same name key. */
  duplicate: boolean;
}

/** How the group registry's Git publication last went (HS2-9EGWC4), mirroring the Rust `RegistrySyncState`. */
export const GROUP_REGISTRY_SYNC_STATES = [
  'synced',
  'local_only',
  'waiting',
  'blocked',
  'failed',
  'untracked',
] as const;
export type GroupRegistrySyncState = (typeof GROUP_REGISTRY_SYNC_STATES)[number];

/** The last Git publication attempt for a project registry. */
export interface RegistrySyncStatus {
  state: GroupRegistrySyncState;
  /** One line for people: what happened or what is needed. */
  detail: string;
  /** Whether that attempt made a commit. */
  committed: boolean;
  /** When it was recorded (RFC 3339, UTC); empty when unknown. */
  at: string;
}

export type GroupRegistrySync = RegistrySyncStatus;

/** The group list: whether names come from a registry, the groups, and the registry's publication status. */
export interface CheckoutGroupList {
  registry: boolean;
  groups: CheckoutGroupSummary[];
  /** Absent without a registry Hot Sheet publishes, before its first attempt, or from an older server. */
  registrySync?: GroupRegistrySync;
}

function parseRegistrySync(value: unknown, what: string): RegistrySyncStatus {
  const sync = record(value, what);
  if (
    typeof sync.state !== 'string' ||
    !(GROUP_REGISTRY_SYNC_STATES as readonly string[]).includes(sync.state) ||
    typeof sync.detail !== 'string' ||
    (sync.committed !== undefined && typeof sync.committed !== 'boolean') ||
    (sync.at !== undefined && typeof sync.at !== 'string')
  )
    invalid(what);
  return {
    state: sync.state as GroupRegistrySyncState,
    detail: sync.detail,
    committed: sync.committed === true,
    at: typeof sync.at === 'string' ? sync.at : '',
  };
}

/**
 * `GET /checkouts/{id}/groups` (HS2-PDSHNN, HS2-9KZSD4). A server before the group registry
 * lists names only, so a missing id reads as that legacy name and missing flags default. The
 * registry's publication status (`registry_sync`, HS2-9EGWC4) is kept when present (HS2-VFYSQK).
 */
export const parseGroupList: ResponseParser<CheckoutGroupList> = (value) => {
  const body = record(value, 'group list');
  if (!Array.isArray(body.groups) || (body.registry !== undefined && typeof body.registry !== 'boolean'))
    invalid('group list');
  const registrySync =
    body.registry_sync === undefined || body.registry_sync === null
      ? undefined
      : parseRegistrySync(body.registry_sync, 'group list');
  const groups = (body.groups as unknown[]).map((entry): CheckoutGroupSummary => {
    const group = record(entry, 'group list');
    if (typeof group.name !== 'string' || typeof group.count !== 'number') invalid('group list');
    if (group.id !== undefined && typeof group.id !== 'string') invalid('group list');
    for (const flag of ['named', 'legacy', 'duplicate'])
      if (group[flag] !== undefined && typeof group[flag] !== 'boolean') invalid('group list');
    const id = typeof group.id === 'string' ? group.id : undefined,
      flag = (key: string) => (typeof group[key] === 'boolean' ? group[key] : undefined);
    return {
      id: id ?? group.name,
      name: group.name,
      count: group.count,
      named: flag('named') ?? true,
      legacy: flag('legacy') ?? id === undefined,
      duplicate: flag('duplicate') ?? false,
    };
  });
  return registrySync
    ? { registry: body.registry === true, groups, registrySync }
    : { registry: body.registry === true, groups };
};

/** `POST /checkouts/{id}/groups` (HS2-9KZSD4): the registry entry a name resolves to. */
export const parseGroupCreate: ResponseParser<{ id: string; name: string; created: boolean }> = (value) => {
  const body = record(value, 'group create');
  if (typeof body.id !== 'string' || typeof body.name !== 'string' || typeof body.created !== 'boolean')
    invalid('group create');
  return body as { id: string; name: string; created: boolean };
};

/** `POST /checkouts/{id}/groups/rename` and `/groups/merge` (HS2-8CDFKR, HS2-9KZSD4). */
export const parseGroupRename: ResponseParser<{ id?: string; name: string; updated: number }> = (value) => {
  const body = record(value, 'group rename');
  if (
    typeof body.name !== 'string' ||
    typeof body.updated !== 'number' ||
    (body.id !== undefined && typeof body.id !== 'string')
  )
    invalid('group rename');
  return body as { id?: string; name: string; updated: number };
};

/** `POST /checkouts/{id}/groups/ungroup` (HS2-8CDFKR). */
export const parseGroupUngroup: ResponseParser<{ updated: number }> = (value) => {
  const body = record(value, 'group ungroup');
  if (typeof body.updated !== 'number') invalid('group ungroup');
  return body as { updated: number };
};

/** `POST /checkouts/{reference}/groups/delete` (HS2-GXKX1Q): the deleted group's name and unassigned members. */
export const parseGroupDelete: ResponseParser<{ name: string; updated: number }> = (value) => {
  const body = record(value, 'group delete');
  if (typeof body.name !== 'string' || typeof body.updated !== 'number') invalid('group delete');
  return body as { name: string; updated: number };
};

/** `POST /checkouts/{reference}/groups/migrate` (HS2-9KZSD4, HS2-9MDX5N): registry entries created or reused and tickets rewritten. */
export interface GroupMigrateResult {
  created: number;
  reused: number;
  updated: number;
}
export const parseGroupMigrate: ResponseParser<GroupMigrateResult> = (value) => {
  const body = record(value, 'group migrate');
  if (typeof body.created !== 'number' || typeof body.reused !== 'number' || typeof body.updated !== 'number')
    invalid('group migrate');
  return { created: body.created, reused: body.reused, updated: body.updated };
};

/* ---- Declarative DTO shapes (HS2-E0AG5E) -------------------------------------------------
 * Each shape names the fields callers rely on. Required fields must have the stated type;
 * optional fields may be absent or `null` (the Rust DTOs serialize `Option::None` as `null`
 * unless skipped) but must otherwise have the stated type; omitted fields are the skipped ones,
 * absent or the stated type but never `null`. Unlisted fields pass through. */

type Check = (field: unknown) => boolean;

const isNumber: Check = (field) => typeof field === 'number' && Number.isFinite(field);
const isObject: Check = (field) => isRecord(field);
const listOf =
  (check: Check): Check =>
  (field) =>
    Array.isArray(field) && field.every(check);
const valuesOf =
  (check: Check): Check =>
  (field) =>
    isRecord(field) && Object.values(field).every(check);
const accepts =
  <T>(parse: ResponseParser<T>): Check =>
  (field) => {
    try {
      parse(field);
      return true;
    } catch {
      return false;
    }
  };

/** A parser for one DTO, with its boolean `check` for nesting and a `list` parser for arrays of it. */
export interface Shape<T> extends ResponseParser<T> {
  check: Check;
  list: ResponseParser<T[]>;
}

function shape<T>(
  what: string,
  required: Record<string, Check>,
  optional: Record<string, Check> = {},
  // HS2-FE0HBN: optional members the Rust DTO skips when unset (`skip_serializing_if`), so the
  // server never sends them as `null`: absent, or the stated type.
  omitted: Record<string, Check> = {},
): Shape<T> {
  const check: Check = (value) =>
    isRecord(value) &&
    Object.entries(required).every(([key, field]) => field(value[key])) &&
    Object.entries(optional).every(
      ([key, field]) => value[key] === undefined || value[key] === null || field(value[key]),
    ) &&
    Object.entries(omitted).every(([key, field]) => value[key] === undefined || field(value[key]));
  const parse = (value: unknown) => (check(value) ? (value as T) : invalid(what));
  const parseList = (value: unknown) => (listOf(check)(value) ? (value as T[]) : invalid(`${what} list`));
  return Object.assign(parse, { check, list: parseList });
}

const project = shape<{ id: string; alias: string }>('project', { id: isString, alias: isString });

export const parseProviderDescriptor = shape<ProviderDescriptor>(
  'provider',
  { connection_id: isString, provider: isString, display_name: isString, locator: isString, capabilities: isObject },
  { default: isBoolean, color: isString, ticket_prefix: isString },
);

const ticketRef = shape<{ connection_id: string; native_id: string }>('ticket reference', {
  connection_id: isString,
  native_id: isString,
});
/** `POST /provider-transfers/copy` (HS2-3AJS22): the new ticket and any fields the copy dropped. */
export const parseTransferOutcome = shape<TransferOutcome>(
  'transfer outcome',
  { operation_id: isString, source: ticketRef.check, destination: ticketRef.check, moved: isBoolean },
  { dropped_fields: listOf(isString) },
);

/** `GET /tts/voices` (HS2-CEZVSE). */
export const parseTtsVoices = shape<TtsVoice>('speech voice', { name: isString, lang: isString }).list;

/** `GET`/`PUT /announcer/settings` (HS2-G3HJZH). */
export const parseAnnouncerAiSettings = shape<AnnouncerAiSettings>('announcer settings', {
  ai_importance: isBoolean,
  ai_rewrite: isBoolean,
});

/** `PUT /checkouts/{reference}/sources/{connection_id}/ticket-prefix` (HS2-8QJ6W3). */
export const parseTicketPrefix = shape<{ ticket_prefix: string }>('ticket prefix', { ticket_prefix: isString });

const advisoryClaim = shape<AdvisoryClaimStatus['projection']['claims'][number]>('advisory claim', {
  worker: isString,
  operation_id: isString,
  expires_unix_ms: isNumber,
});
const advisoryProjection = shape<AdvisoryClaimStatus['projection']>('advisory claim projection', {
  claims: listOf(advisoryClaim.check),
  conflicted: isBoolean,
  invalid_markers: isNumber,
});
const pendingAdvisoryOperation = shape<AdvisoryClaimStatus['pending_operations'][number]>(
  'pending advisory operation',
  {
    operation_id: isString,
    state: (value) => isString(value) && ['queued', 'confirmed', 'needs_attention', 'expired'].includes(value),
  },
);
export const parseAdvisoryClaimStatus = shape<AdvisoryClaimStatus>('advisory claim status', {
  projection: advisoryProjection.check,
  provisional: isBoolean,
  remote_verified: isBoolean,
  automatic_handoff_safe: isBoolean,
  pending_operation_ids: isStringArray,
  pending_operations: listOf(pendingAdvisoryOperation.check),
});

export const parseProviderConnection = shape<ProviderConnection>(
  'provider connection',
  { id: isString, provider: isString, locator: isString },
  { name: isString, default: isBoolean, settings: isObject, disabled: isBoolean, projects: listOf(project.check) },
);

export const parseSourceDetach = shape<SourceDetach>(
  'source removal',
  { checkout_id: isString, connection_id: isString },
  { unlinked: isBoolean, removed_connection: isBoolean, still_used_by: isStringArray },
);

/** `GET /accounts`: the Rust `Account` always sends `host` and `managed` and omits unset `base_url`/`identity` (HS2-FE0HBN). */
export const parseProviderAccount = shape<ProviderAccount>(
  'account',
  {
    id: isString,
    provider: isString,
    host: isString,
    managed: isBoolean,
    sources: listOf(isObject),
    projects: listOf(project.check),
  },
  {},
  { base_url: isString, identity: isString },
);

export const parseGitHubRepositoryAccess = shape<GitHubRepositoryAccess>(
  'GitHub repositories',
  { repositories: isStringArray },
  { installations: listOf(isObject), install_url: isString },
);

export const parseGitHubAuthStart = shape<GitHubAuthStart>('GitHub sign-in', {
  session_id: isString,
  user_code: isString,
  verification_uri: isString,
  expires_in: isNumber,
});

export const parseGitHubAuthStatus = shape<GitHubAuthStatus>(
  'GitHub sign-in status',
  { state: isString },
  { credential_reference: isString, message: isString },
);

const note = shape('note', { id: isString, kind: isString, text: isString }, { created_at: isString });
const attachment = shape('attachment', { id: isString, filename: isString }, { annotations: listOf(isObject) });

export const parseTicket = shape<Ticket>(
  'ticket',
  { qualified_id: isString, native_id: isString, connection_id: isString, title: isString },
  { status: isString, notes: listOf(note.check), attachments: listOf(attachment.check) },
);

const projectTicketRef = shape<ProjectTicketRef>('project ticket reference', {
  project_id: isString,
  connection_id: isString,
  native_id: isString,
});

/** A link from an orchestration ticket to a ticket in a declared target (HS2-AZ15GA). */
const orchestrationLink = shape<OrchestrationLink>(
  'orchestration link',
  { target_id: isString, connection_id: isString, relation: isString },
  { native_id: isString, operation_id: isString },
);

/** A recorded actor such as a ticket's creator (HS2-9FPHWY): a role, an optional stable id, and
 * for an AI creator acting for a person, `on_behalf_of` (HS2-BZQ5V6). */
const actor = shape<NoteActor>('actor', { role: isString }, { id: isString, on_behalf_of: isString });

const rowOptional: Record<string, Check> = {
  id: isString,
  title: isString,
  status: isString,
  up_next: isBoolean,
  feedback_needed: isBoolean,
  needs_review: isBoolean,
  tags: isStringArray,
  blocked_by: isStringArray,
  milestone: isString,
  due_on: isString,
  follow_ups: listOf(projectTicketRef.check),
  orchestration_links: listOf(orchestrationLink.check),
  claim_count: isNumber,
  created_by: actor.check,
  notes: listOf(note.check),
};
const fullTicketRequired: Record<string, Check> = {
  id: isString,
  slug: isString,
  title: isString,
  notes: listOf(note.check),
  attachments: listOf(attachment.check),
};

/** Validate the full row before exposing the app's complete-row interface. */
export const parseTicketRow: ResponseParser<TicketRow> = (value) => {
  const row = ticketRowReplySchema.safeParse(value);
  if (!row.success) return invalid('ticket row');
  return row.data as TicketRow;
};

export const parseTicketRows: ResponseParser<TicketRow[]> = (value) => list(value, 'ticket row list', parseTicketRow);

export function parseProjectedTicketRows(fields: string): ResponseParser<ProjectedTicketRow[]> {
  const schema = ticketRowResponseSchema(fields);
  return (value) =>
    list(value, 'ticket row list', (item) => {
      const row = schema.safeParse(item);
      return row.success ? row.data : invalid('ticket row');
    });
}

export const parseProviderQueueObservation: ResponseParser<ProviderQueueObservation> = (value) => {
  const what = 'provider queue observation',
    body = record(value, what);
  if (!isBoolean(body.truncated) || !isBoolean(body.watch_ready)) return invalid(what);
  return { items: parseTicketRows(body.items), truncated: body.truncated, watch_ready: body.watch_ready };
};

export const parseFullTicket = shape<FullTicket>('ticket', fullTicketRequired, {
  ...rowOptional,
  follow_up_link_error: isString,
  warnings: isStringArray,
});

/**
 * A checkout-scoped full ticket, which names its source `store` when the route knows it; the
 * field is type-checked when present but not required, as before this parser existed.
 */
const FEEDBACK_ROUTES = new Set([
  'live_claim',
  'asker',
  'last_session',
  'chosen_primary',
  'primary',
  'only_session',
  'person_chose',
]);
const optionalString = (value: unknown) => value === undefined || typeof value === 'string';

export const parseFeedbackDelivery: ResponseParser<FeedbackDelivery> = (value) => {
  if (!isRecord(value) || typeof value.note_id !== 'string' || !optionalString(value.fallback_from))
    return invalid('feedback delivery');
  if (
    (value.status === 'sent' || value.status === 'queued') &&
    typeof value.connection_id === 'string' &&
    (value.route === undefined || (typeof value.route === 'string' && FEEDBACK_ROUTES.has(value.route))) &&
    optionalString(value.tool) &&
    optionalString(value.worker)
  )
    return value as FeedbackDelivery;
  if (value.status === 'start' || value.status === 'not_shared') return value as FeedbackDelivery;
  if (
    value.status === 'choose' &&
    Array.isArray(value.sessions) &&
    value.sessions.every(
      (session) =>
        isRecord(session) &&
        typeof session.id === 'string' &&
        typeof session.tool === 'string' &&
        (session.worker === undefined || typeof session.worker === 'string'),
    )
  )
    return value as FeedbackDelivery;
  return invalid('feedback delivery');
};

export const parseStoredTicket = shape<FullTicket & { store: string; feedback_delivery?: FeedbackDelivery }>(
  'ticket',
  fullTicketRequired,
  {
    ...rowOptional,
    follow_up_link_error: isString,
    store: isString,
    warnings: isStringArray,
    feedback_delivery: (value) => {
      try {
        parseFeedbackDelivery(value);
        return true;
      } catch {
        return false;
      }
    },
  },
  { checkout_phase_estimate_ms: (value) => typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 },
);

export const parseProviderOutboxOperation = shape<ProviderOutboxOperation>(
  'provider outbox operation',
  { operation_id: isString, connection_id: isString, native_id: isString, state: isString },
  { attempts: isNumber, next_attempt_at: isNumber, last_error: isString, conflict: isObject },
);

export const parseQueuedProviderResult = shape<QueuedProviderResult>('queued provider update', {
  operation_id: isString,
  state: isString,
  ticket: parseFullTicket.check,
});

export const parseCheckoutRelink = shape<{ checkouts: Checkout[]; connection_id: string }>('source relink', {
  checkouts: accepts(parseCheckouts),
  connection_id: isString,
});

const ticketPage = shape<CheckoutTicketPage<unknown>>(
  'ticket page',
  {
    items: Array.isArray,
    // Keep the validated wire object so newer host fields survive.
    counts: (value) => checkoutTicketCountsSchema.safeParse(value).success,
  },
  { next_cursor: isString, source_errors: isStringArray, expression_applied: isBoolean },
);
const ticketRowsPage = shape<CheckoutTicketRowsPage<unknown>>(
  'ticket page',
  { items: Array.isArray },
  { next_cursor: isString, source_errors: isStringArray, expression_applied: isBoolean },
);
/** `page_size` requests always receive the page envelope; a bare row list is rejected (HS2-5T7QHE). */
export function parseCheckoutTicketPageWith<Row>(
  parseRows: ResponseParser<Row[]>,
): ResponseParser<CheckoutTicketPage<Row>> {
  return (value) => {
    const page = ticketPage(value);
    return { ...page, items: parseRows(page.items) };
  };
}

export function parseCheckoutTicketRowsPageWith<Row>(
  parseRows: ResponseParser<Row[]>,
): ResponseParser<CheckoutTicketRowsPage<Row>> {
  return (value) => {
    const page = ticketRowsPage(value);
    return { ...page, items: parseRows(page.items) };
  };
}

export const parseCheckoutTicketPage = parseCheckoutTicketPageWith(parseTicketRows);
export const parseCheckoutTicketRowsPage = parseCheckoutTicketRowsPageWith(parseTicketRows);

export const parseCalibrationReport = shape<CalibrationReport>('confidence report', {
  completions: isNumber,
  scored: isNumber,
  bands: listOf(isObject),
  events: listOf(isObject),
});

const phaseDistribution = shape<PhaseDistribution>('phase distribution', {
  median_ms: isNumber,
  p75_ms: isNumber,
  p90_ms: isNumber,
  total_ms: isNumber,
});
const phaseStats = shape<PhaseStats>('phase row', {
  phase: isString,
  label: isString,
  tickets: isNumber,
  wall: phaseDistribution.check,
  active: phaseDistribution.check,
});
/** `GET /checkouts/{id}/phase-report` (HS2-QYXMM7); the per-ticket drill-down passes through unread. */
export const parsePhaseReport = shape<PhaseReport>(
  'phase report',
  { completed_tickets: isNumber, tickets_with_phases: isNumber, phases: listOf(phaseStats.check) },
  {},
  { since: isString, until: isString },
);

const numericMap: Check = (field) =>
  isObject(field) &&
  Object.values(field as Record<string, unknown>).every((value) => typeof value === 'number' && Number.isFinite(value));
const durationSummary = shape<CheckoutAnalytics['stores'][number]['ticket_flow']['cycle_time_seconds']>(
  'cycle-time summary',
  { samples: isNumber, average: isNumber, p50: isNumber, p95: isNumber },
);
const ticketFlowSummary = shape<CheckoutAnalytics['stores'][number]['ticket_flow']>('ticket-flow summary', {
  total: isNumber,
  open: isNumber,
  completed: isNumber,
  current_by_status: numericMap,
  current_by_category: numericMap,
  throughput_by_day: numericMap,
  cycle_time_seconds: accepts(durationSummary),
  historical_cumulative_flow_available: isBoolean,
});
const usageRollup = shape<CheckoutAnalytics['stores'][number]['usage']>('usage rollup', {
  events: isNumber,
  tokens_in: isNumber,
  tokens_out: isNumber,
  cost_usd: isNumber,
  by_model: numericMap,
  by_ticket: numericMap,
  by_day: numericMap,
});
const analyticsStore = shape<CheckoutAnalytics['stores'][number]>('analytics store', {
  store_id: isString,
  ticket_flow: accepts(ticketFlowSummary),
  usage: accepts(usageRollup),
});
const unavailableAnalyticsSource = shape<CheckoutAnalytics['unavailable_sources'][number]>(
  'unavailable analytics source',
  { connection_id: isString, provider: isString },
);
export const parseCheckoutAnalytics = shape<CheckoutAnalytics>('checkout analytics', {
  stores: listOf(analyticsStore.check),
  unavailable_sources: listOf(unavailableAnalyticsSource.check),
});

/* ---- Live state (HS2-JTTQMY) ----------------------------------------------------------- */
const liveWords = new Set(['active', 'stopped', 'may_be_stuck', 'stalled', 'halted', 'waiting_on_you']);
const isLiveWord: Check = (field) => typeof field === 'string' && liveWords.has(field);
const isNullableNumber: Check = (field) => field === null || isNumber(field);
const isNullableString: Check = (field) => field === null || isString(field);
const liveClaim = shape('live claim', {
  ticket: isString,
  slug: isString,
  title: isString,
  worker: isString,
  phase: isNullableString,
  claimed_at_ms: isNullableNumber,
  lease_expires_at_ms: isNumber,
  eta_at_ms: isNullableNumber,
});
const liveActivity = shape('live activity', {
  word: isLiveWord,
  active_since_ms: isNullableNumber,
  stopped_at_ms: isNullableNumber,
  last_progress_ms: isNullableNumber,
  idle_deadline_ms: isNullableNumber,
  stalled: listOf(shape('live stalled claim', { slug: isString, worker: isString }).check),
  halted: listOf(shape('live halt', { worker: isString, message: isString, at_ms: isNumber }).check),
  causes: listOf(
    shape('live cause', {
      kind: (field) => field === 'usage_limit' || field === 'awaiting_input',
      worker: isString,
      terminal: isNullableString,
      since_ms: isNumber,
      resets_at_ms: isNullableNumber,
      prompt: (field) => field === null || field === 'permission' || field === 'question',
    }).check,
  ),
});
const liveWaiting = shape('live waiting', {
  count: isNumber,
  tickets: listOf(
    shape('live waiting ticket', {
      ticket: isString,
      slug: isString,
      title: isString,
      reason: (field) => field === 'feedback' || field === 'review',
    }).check,
  ),
});
const liveRates = shape('live rates', {
  tokens: shape(
    'live token rate',
    {
      window_minutes: isNumber,
      minutes: listOf(shape('live token minute', { start_ms: isNumber, tokens: isNumber }).check),
      peak_per_minute: isNumber,
    },
    {},
    // HS2-TRZGT3: 12 hourly buckets; an older server omits them.
    {
      hours: listOf(shape('live token hour', { start_ms: isNumber, tokens: isNumber }).check),
      // HS2-2W0XBE: the AI graph's 10 s buckets; an older server omits them.
      bucket_ms: isNumber,
      buckets: listOf(shape('live token bucket', { start_ms: isNumber, tokens: isNumber }).check),
    },
  ).check,
  tickets_updated: shape('live updated rate', {
    window_minutes: isNumber,
    at_ms: listOf(isNumber),
    peak_per_hour: isNumber,
  }).check,
});
// HS2-M8HHEA: main CI status reported by a linked checkout's CI watcher.
const liveCiStatuses = new Set(['unavailable', 'queued', 'in_progress', 'success', 'failure', 'cancelled']);
const liveCi = shape(
  'live CI',
  {
    status: (field) => typeof field === 'string' && liveCiStatuses.has(field),
    checkout: isNullableString,
    branch: isNullableString,
    sha: isNullableString,
    run_url: isNullableString,
    workflow: isNullableString,
    started_at_ms: isNullableNumber,
    finished_at_ms: isNullableNumber,
    reported_at_ms: isNullableNumber,
  },
  // HS2-D3JJ49: an older server omits the verification members; a newer one sends them, null while unavailable.
  {
    verification: (field) => field === 'verified' || field === 'transient' || field === 'unverifiable',
    verify_by_ms: isNumber,
  },
);
export const parseLiveStoreState = shape<LiveStoreState>(
  'live state',
  {
    store: isString,
    root: isString,
    name: isString,
    checkouts: isStringArray,
    epoch_ms: isNumber,
    revision: isNumber,
    state: isLiveWord,
    activity: liveActivity.check,
    claims: listOf(liveClaim.check),
    workers: shape('live workers', { live: isNumber, expected: isNumber }).check,
    waiting: liveWaiting.check,
    // An older server still sends `runway` (removed by HS2-5A83MR); extra members are ignored.
    rates: liveRates.check,
  },
  {},
  // HS2-M8HHEA: an older server omits `ci`; HS2-D3JJ49: and `ci_runs`.
  // HS2-23AEMM: legacy store metadata has no `instance_id`.
  { ci: liveCi.check, ci_runs: listOf(liveCi.check), instance_id: isString },
);
export const parseLiveStateList = shape<LiveStateList>('live state list', {
  epoch_ms: isNumber,
  stores: listOf(parseLiveStoreState.check),
});
const isHistoryState: Check = (field) => field === 'waiting_on_ci' || isLiveWord(field);
export const parseLiveTokenTotal = shape<LiveTokenTotal>(
  'live tokens',
  {
    store: isString,
    since_ms: isNumber,
    until_ms: isNumber,
    tokens: isNumber,
    complete: isBoolean,
  },
  {},
  { cost_usd: isNumber, unpriced_tokens: isNumber },
);

export const parseLiveHistoryList = shape<LiveHistoryList>('live history', {
  since_ms: isNumber,
  until_ms: isNumber,
  stores: listOf(
    shape('live history store', {
      store: isString,
      name: isString,
      checkouts: isStringArray,
      segments: listOf(
        shape('live history segment', { state: isHistoryState, start_ms: isNumber, end_ms: isNumber }).check,
      ),
      completions: listOf(shape('live history completion', { slug: isString, at_ms: isNumber }).check),
    }).check,
  ),
});

export const parseCheckoutActivity: ResponseParser<CheckoutActivityEvent[]> = (value) =>
  list(value, 'checkout activity', (entry) => {
    const item = record(entry, 'checkout activity entry');
    requiredString(item, 'store_id', 'checkout activity entry');
    const event = record(item.event, 'activity event');
    for (const key of ['id', 'ts', 'tool', 'kind', 'summary']) requiredString(event, key, 'activity event');
    if (!['low', 'normal', 'high'].includes(String(event.importance))) invalid('activity event');
    for (const key of ['project', 'ticket', 'session']) optionalOf(event, key, 'activity event', isString);
    return entry as CheckoutActivityEvent;
  });

export const parseCurrentDiff: ResponseParser<{ diff: string; truncated: boolean }> = (value) => {
  const item = record(value, 'current diff');
  requiredString(item, 'diff', 'current diff');
  if (typeof item.truncated !== 'boolean') invalid('current diff');
  return item as { diff: string; truncated: boolean };
};

const isSizeLevel: Check = (field) => field === 'ok' || field === 'warning' || field === 'critical';
const repositorySizeEntry = shape<RepositorySizeEntry>(
  'repository size entry',
  { kind: isString, label: isString, locator: isString, status: isString, level: isSizeLevel },
  {
    connection_id: isString,
    provider: isString,
    git: shape('git object size', { total_bytes: isNumber, packed_bytes: isNumber, loose_bytes: isNumber }).check,
    attachments: shape('attachment size', { bytes: isNumber, files: isNumber, truncated: isBoolean }).check,
    shared_with_code: isBoolean,
    detail: isString,
  },
);
/** `GET /checkouts/{id}/repository/size` (HS2-QF44T7). */
export const parseRepositorySizeReport = shape<RepositorySizeReport>('repository size', {
  checkout_id: isString,
  thresholds: shape('size thresholds', { warning_bytes: isNumber, critical_bytes: isNumber }).check,
  level: isSizeLevel,
  entries: listOf(repositorySizeEntry.check),
});

const TICKET_STORE_SYNC_STATES = new Set([
  'not_repository',
  'no_remote',
  'pending',
  'up_to_date',
  'synced',
  'offline',
  'push_raced',
  'rejected',
  'conflict',
  'blocked',
  'rebase_in_progress',
  'history_recovery_required',
]);
const TICKET_STORE_AI_HELP_OUTCOMES = new Set(['session_asked', 'started', 'finished', 'failed', 'ticket_only']);
const ticketStoreAiHelp = shape<NonNullable<TicketStoreSyncHealth['ai_help']>>(
  'ticket store AI help',
  {
    outcome: (field) => typeof field === 'string' && TICKET_STORE_AI_HELP_OUTCOMES.has(field),
    mode: (field) => field === 'off' || field === 'session' || field === 'start',
    asked_at: isString,
  },
  {},
  { tool: isString, ticket: isString, finished_at: isString, reason: isString },
);
const ticketStoreSyncHealth = shape<TicketStoreSyncHealth>(
  'ticket store sync health',
  {
    state: (field) => typeof field === 'string' && TICKET_STORE_SYNC_STATES.has(field),
    syncing: isBoolean,
    unpublished_commits: isNumber,
    incoming_commits: isNumber,
    consecutive_failures: isNumber,
  },
  {},
  {
    upstream: isString,
    last_attempt_at: isString,
    last_success_at: isString,
    reason: isString,
    oversized: listOf(shape('oversized object', { path: isString, bytes: isNumber, limit_bytes: isNumber }).check),
    next_action: isString,
    attachment_repair_pending: isBoolean,
    merge_repair: shape(
      'bounded merge repair',
      {
        at: isString,
        head: isString,
        upstream: isString,
        trigger: (field) =>
          typeof field === 'string' && ['large_divergence', 'replay_conflict', 'requested'].includes(field),
        outcome: (field) =>
          typeof field === 'string' &&
          ['started', 'merged', 'conflict', 'unsupported', 'concurrent_write', 'locked'].includes(field),
      },
      {},
      { commit: isString },
    ).check,
    merge_driver: (field) => field === 'registered' || field === 'repaired' || field === 'missing',
    merge_driver_repaired_at: isString,
    ai_help: ticketStoreAiHelp.check,
    stranded_saved_writes: listOf(
      shape('stranded saved writes', { backup_ref: isString, paths: listOf(isString) }).check,
    ),
  },
);
/** `GET /checkouts/{id}/repository/sync` (HS2-ADHFKZ). */
export const parseTicketStoreSyncReport = shape<TicketStoreSyncReport>('ticket store sync', {
  checkout_id: isString,
  stores: listOf(
    shape('ticket store sync entry', {
      connection_id: isString,
      label: isString,
      locator: isString,
      health: ticketStoreSyncHealth.check,
    }).check,
  ),
});

const attachmentRepairBlob = shape<AttachmentRepairBlob>('attachment repair blob', {
  path: isString,
  object_id: isString,
  size: isNumber,
  sha256: isString,
});
const attachmentRepairPlan = shape<AttachmentRepairPlan>('attachment repair plan', {
  inventory: shape<AttachmentRepairPlan['inventory']>('attachment repair inventory', {
    branch: isString,
    publication_remote: isString,
    publication_ref: isString,
    publication_destination: isString,
    local_head: isString,
    upstream_head: isString,
    limit_bytes: isNumber,
    blobs: listOf(attachmentRepairBlob.check),
  }).check,
  candidate_head: isString,
  candidate_tree: isString,
  converted: listOf(attachmentRepairBlob.check),
  confirmation: isString,
});
const attachmentRepairPreview = shape<Extract<AttachmentRepairResponse, { status: 'preview' }>>(
  'attachment repair preview',
  {
    status: (value) => value === 'preview',
    plan: attachmentRepairPlan.check,
  },
);
const attachmentRepairApplied = shape<Extract<AttachmentRepairResponse, { status: 'applied' }>>(
  'attachment repair result',
  {
    status: (value) => value === 'applied',
    result: shape('attachment repair heads', { old_head: isString, new_head: isString }).check,
  },
);
/** The attachment-name repair result (HS2-39CT3J). */
export const parseAttachmentNameRepairResult = shape<AttachmentNameRepairResult>('attachment name repair', {
  repaired: listOf(
    shape('repaired attachment names', {
      id: isString,
      slug: isString,
      renames: listOf(shape('attachment rename', { from: isString, to: isString }).check),
    }).check,
  ),
  refused: listOf(shape('refused attachment names', { reason: isString }, { id: isString, slug: isString }).check),
});
export function parseAttachmentRepairResponse(value: unknown): AttachmentRepairResponse {
  if (!isRecord(value)) return invalid('attachment repair response');
  if (value.status === 'preview') return attachmentRepairPreview(value);
  if (value.status === 'applied') return attachmentRepairApplied(value);
  if (value.status === 'recovered') return { status: 'recovered' };
  return invalid('attachment repair response');
}

const compactionCandidate = shape<CompactionPlan['candidates'][number]>('compaction candidate', {
  ticket_id: isString,
  ticket_slug: isString,
  attachment_id: isString,
  filename: isString,
  path: isString,
  bytes: isNumber,
  sha256: isString,
  reason: (value) => value === 'duplicate' || value === 'oversized' || value === 'orphaned',
});
export const parseCompactionPlan = shape<CompactionPlan>('compaction plan', {
  head: isString,
  branch: isString,
  min_age_days: isNumber,
  oversized_bytes: isNumber,
  candidates: listOf(compactionCandidate.check),
  reclaimable_payload_bytes: isNumber,
  fingerprint: isString,
});
export const parseCompactionResult = shape<CompactionResult>('compaction result', {
  old_head: isString,
  new_head: isString,
  backup: isString,
  candidates_removed: isNumber,
  git_bytes_before: isNumber,
  git_bytes_after: isNumber,
  recovery: listOf(isString),
});

export const parseCorruptTicket = shape<CorruptTicket>(
  'corrupt ticket',
  { store: isString, path: isString, error: isString },
  { store_path: isString, id: isString, slug: isString, error_code: isString },
);

const ticketUsageEvent = shape<TicketUsage['events'][number]>(
  'ticket usage event',
  { ts: isString, tool: isString, tokens_in: isNumber, tokens_out: isNumber },
  { model: isString, cost_usd: isNumber, session: isString },
);
export const parseTicketUsage = shape<TicketUsage>('ticket usage', {
  events: listOf(ticketUsageEvent.check),
  settled_cost_usd: isNumber,
  settled_through: isString,
});

export const parseDuplicateBacklinks = shape<DuplicateBacklinkResponse>('duplicate backlinks', {
  backlinks: listOf(isObject),
  inaccessible_projects: listOf(isObject),
});

const noteDoctorFinding = shape<NoteDoctorReport['findings'][number]>('note doctor finding', {
  id: isString,
  note_id: isString,
  description: isString,
  proposed_operation: isString,
});
export const parseNoteDoctorReport = shape<NoteDoctorReport>('note doctor report', {
  ticket_id: isString,
  findings: listOf(noteDoctorFinding.check),
});

export const parseFilePath = shape<{ path: string }>('file path', { path: isString });

const repositoryFile = shape<RepositoryFile>(
  'repository file',
  { path: isString },
  { original_path: isString, staged: isString, unstaged: isString, untracked: isBoolean, conflicted: isBoolean },
);
const commit = shape<CodeReviewCommit>(
  'commit',
  { sha: isString, short_sha: isString, subject: isString },
  { body: isString, committed_at: isString, refs: listOf(isObject), unmerged: isObject },
);

/** `repository/status|init|remote`: an uninitialized repository omits the counts, so every field is optional. */
const freshnessStates = new Set(['current', 'changed', 'unknown', 'unchecked', 'unavailable']);
const freshnessReasons = new Set(['detached', 'no_upstream', 'local_upstream', 'remote_branch_missing']);
/** HS2-QFCZFM: the read-only remote-tip check's result. */
export const parseRemoteFreshness = shape<RemoteFreshness>('repository remote freshness', {
  state: (field) => typeof field === 'string' && freshnessStates.has(field),
  reason: (field) => field === null || (typeof field === 'string' && freshnessReasons.has(field)),
  remote: isNullableString,
  remote_ref: isNullableString,
  remote_tip: isNullableString,
  tracking_tip: isNullableString,
  checked_at_ms: isNullableNumber,
  last_success_ms: isNullableNumber,
  error: isNullableString,
});

export const parseRepositoryStatus = shape<RepositoryStatus>(
  'repository status',
  {},
  {
    initialized: isBoolean,
    branch: isString,
    ahead: isNumber,
    behind: isNumber,
    staged: isNumber,
    unstaged: isNumber,
    untracked: isNumber,
    conflicted: isNumber,
    files: listOf(repositoryFile.check),
    commits: listOf(commit.check),
    ranges: listOf(isObject),
    remote_freshness: parseRemoteFreshness.check,
  },
);

export const parseRepositoryFilePage = shape<RepositoryPage<RepositoryFile>>(
  'repository files',
  { items: listOf(repositoryFile.check) },
  { next_cursor: isNumber },
);

const milestoneCommit = shape<MilestoneCommit>('milestone commit', {
  sha: isString,
  short_sha: isString,
  subject: isString,
  committed_at: isString,
  tickets: isStringArray,
  default_branch_state: (value) => value === 'merged' || value === 'unmerged' || value === 'unknown',
});

export const parseMilestoneCommitPage = shape<MilestoneCommitPage>(
  'milestone commits',
  { items: listOf(milestoneCommit.check), history_truncated: isBoolean, unavailable_sources: isNumber },
  { next_cursor: isNumber, default_branch: isString },
);

export const parseRepositoryCommitPage = shape<RepositoryPage<CodeReviewCommit>>(
  'repository commits',
  { items: listOf(commit.check) },
  { next_cursor: isNumber },
);

const followUpEvidence = shape<FollowUpEvidence>(
  'follow-up evidence',
  {
    target: projectTicketRef.check,
    state: (value) =>
      value === 'resolved' ||
      value === 'missing' ||
      value === 'deleted' ||
      value === 'unavailable' ||
      value === 'invalid',
  },
  { slug: isString, title: isString, native_url: isString },
);

export const parseCodeReview = shape<CodeReview>(
  'code review',
  { commits: listOf(commit.check), ranges: listOf(isObject) },
  {
    checkout_behind_main: isBoolean,
    difftool: isString,
    truncated: isBoolean,
    summary: isObject,
    files: listOf(isObject),
    follow_ups: listOf(followUpEvidence.check),
  },
);

const parsePermissionSecretSuggestion = shape<PermissionSecretSuggestion>('permission secret suggestion', {
  start: isNumber,
  end: isNumber,
  label: isString,
  placeholder: (field) => field === 'token' || field === 'quoted',
});

export const parsePermissionRequest = shape<PermissionRequest>(
  'permission request',
  { id: isNumber, connection: isString, tool: isString, action: isString },
  {
    project: isString,
    agent: isString,
    always_allow_supported: isBoolean,
    suggestions: listOf(parsePermissionSecretSuggestion.check),
    // HS2-XHQ1EH: the orchestrator requester kind and what it concerns.
    requester: (field) => field === 'orchestrator' || field === 'setup_refresh',
    // HS2-K99RB5: the files an "ask first" project-open refresh would change.
    setup_refresh: (field) =>
      isRecord(field) &&
      typeof field.checkout_id === 'string' &&
      typeof field.project_label === 'string' &&
      typeof field.fingerprint === 'string' &&
      Array.isArray(field.files) &&
      field.files.every((file) => typeof file === 'string'),
    orchestrator: (field) =>
      isRecord(field) &&
      typeof field.request_id === 'string' &&
      typeof field.owner_label === 'string' &&
      typeof field.target_label === 'string' &&
      typeof field.action === 'string',
  },
);

export const parsePermissionDecision = shape<{
  connection: string;
  decision: 'allow' | 'deny';
  persisted: boolean;
  also_resolved?: number[];
}>(
  'permission decision',
  { connection: isString, decision: (field) => field === 'allow' || field === 'deny' },
  { persisted: isBoolean, also_resolved: listOf(isNumber) },
);

/** HS2-KR28FS: the hosting machine's answer to a hand-back; `refused` names why nothing changed. */
export const parseHostedHandBackReply = shape<{ refused?: string }>(
  'hosted hand-back reply',
  {},
  { refused: isString, session: isObject },
);

/** A remembered permission answer (HS2-JNHAYB). */
export const parsePermissionRule = shape<PermissionRule>(
  'permission rule',
  {
    project: isString,
    tool: isString,
    action: isString,
    decision: (field) => field === 'allow' || field === 'deny',
    scope: (field) => field === 'chat' || field === 'session' || field === 'always',
  },
  {
    connection: isString,
    description: isString,
    exact_action: isString,
    match_type: (field) => field === 'exact' || field === 'template' || field === 'regex' || field === 'tool',
    pattern: (field) =>
      typeof field === 'object' &&
      field !== null &&
      !Array.isArray(field) &&
      (field as Record<string, unknown>).version === 1 &&
      ((field as Record<string, unknown>).kind === 'template' || (field as Record<string, unknown>).kind === 'regex') &&
      typeof (field as Record<string, unknown>).expression === 'string',
    // HS2-XHQ1EH: a remembered orchestrator rule's key.
    orchestrator: (field) =>
      isRecord(field) &&
      typeof field.rule_id === 'string' &&
      typeof field.owner_label === 'string' &&
      typeof field.target_label === 'string' &&
      typeof field.action === 'string',
  },
);

export interface LegacyPermissionPreview {
  checkout: string;
  project_name: string;
  source: string;
  count: number;
}

export const parseLegacyPermissionPreview = shape<LegacyPermissionPreview>('legacy permission preview', {
  checkout: isString,
  project_name: isString,
  source: isString,
  count: isNumber,
});
export const parseLegacyPermissionDiscardOutcome = shape<{ discarded: number }>('legacy permission discard outcome', {
  discarded: isNumber,
});

const isContextAvailability: Check = (field) =>
  field === 'available' || field === 'stale' || field === 'unavailable' || field === 'unsupported';
const driveContextUsage = shape<DriveContextUsage>(
  'drive context usage',
  { observed_at_ms: isNumber, availability: isContextAvailability },
  { context_window_tokens: isNumber, used_tokens: isNumber },
);
const driveUsageObservation = shape<NonNullable<DriveProviderUsage['observation']>>(
  'drive usage observation',
  { observed_at_ms: isNumber },
  { context: driveContextUsage.check },
);
/** HS2-RH6AJ3: `GET /checkouts/{reference}/drive/connections/{id}/provider-usage`. */
export const parseDriveProviderUsage = shape<DriveProviderUsage>(
  'drive provider usage',
  { provider: isString, as_of_ms: isNumber },
  { observation: driveUsageObservation.check },
);

export const parseToolConnection = shape<ToolConnection>(
  'tool connection',
  { id: isString, tool: isString, project: isString, role: isString, busy: isBoolean },
  {
    source: isString,
    actions: isStringArray,
    session_id: isString,
    last_error: isString,
    turn_id: isString,
    model: isString,
    effort: isString,
    permission_mode: isString,
    turn_started_at_ms: isNumber,
    last_event_at_ms: isNumber,
    in_flight_tool: isObject,
    launch: (value: unknown): value is LaunchOutcome => parseLaunchOutcome(value) !== undefined,
  },
);

export const parseMessageConnectionReceipt = shape<MessageConnectionReceipt>(
  'session message receipt',
  { delivered: isBoolean, mechanism: isString, confirmed: isBoolean },
  { session_id: isString },
);

export const parseAiToolDescriptor = shape<AiToolDescriptor>(
  'AI tool',
  { id: isString, display_name: isString, models: listOf(isObject) },
  {
    default_model: isString,
    default_effort: isString,
    actions: isStringArray,
    permission_modes: listOf(isObject),
    default_permission_mode: isString,
  },
);

export const parseAiToolDefaults = shape<AiToolDefaults>(
  'AI settings',
  { tool: isString },
  {
    fallback_tools: isStringArray,
    configured_tool_order: isStringArray,
    model: isString,
    effort: isString,
    permission_mode: isString,
    providers: valuesOf(isObject),
  },
);

export const parseToolSession = shape<ToolSession>('tool session', {
  connection_id: isString,
  tool: isString,
  project: isString,
  session_id: isString,
});

const terminalOptional: Record<string, Check> = {
  launch: (value: unknown): value is LaunchOutcome => parseLaunchOutcome(value) !== undefined,
  seed: (value: unknown): value is TerminalContinueSeed => parseContinueSeed(value) !== undefined,
  exit_code: isNumber,
  kind: isString,
  tool: isString,
  cwd: isString,
  launch_cwd: isString,
  name: isString,
  progress: isNumber,
  halt: isObject,
  question: (value) =>
    isRecord(value) && (value.delivery === undefined || value.delivery === 'pending' || value.delivery === 'uncertain'),
  ai_connection: isObject,
  last_hook_report: isObject,
  mcp_connected: isBoolean,
  feedback_primary: isBoolean,
  // HS2-H3S7YQ: a person chose this primary; the session may be chosen.
  feedback_primary_chosen: isBoolean,
  feedback_eligible: isBoolean,
  // HS2-G2X7RT: an orchestrator's session whose tool has not reported its start.
  tool_ready: isBoolean,
  // HS2-6MNMVB: the hosted orchestrator session behind the tab.
  orchestrator: (value) =>
    isRecord(value) &&
    isString(value.checkout_id) &&
    isString(value.operation_id) &&
    isString(value.project) &&
    (value.owner === 'orchestrator' || value.owner === 'human') &&
    isBoolean(value.paused),
};

/** HS2-HVKS7M: the hosted stop's answer; the session view it may carry is not read. */
export const parseHostedStop = shape<{ stopped: boolean; reason?: string }>(
  'hosted session stop',
  { stopped: isBoolean },
  { reason: isString },
);

export const parseTerminalInfo = shape<TerminalInfo>(
  'terminal',
  { id: isString, alive: isBoolean, busy: isBoolean },
  terminalOptional,
);

export const parseTerminalRead = shape<TerminalRead>(
  'terminal',
  { id: isString, alive: isBoolean, busy: isBoolean, scrollback: isString },
  terminalOptional,
);

export const parseTerminalName = shape<TerminalName>('terminal name', { id: isString }, { name: isString });

export const parseTerminalSettings = shape<TerminalSettings>('terminal settings', {
  inherit_global_shell_history: isBoolean,
});

/** Project-local automatic permission choice (HS2-QAGSJK). */
export const parsePermissionAutomationSettings = shape<PermissionAutomation & { configured: boolean }>(
  'permission automation settings',
  {
    configured: isBoolean,
    action: (value): value is PermissionAutomation['action'] =>
      value === 'off' || value === 'allow' || value === 'deny',
    delayMs: isNumber,
  },
);

/** `GET`/`PUT /terminal-limits` (HS2-Y5DYC0). */
export const parseTerminalLimits: ResponseParser<TerminalLimits> = (value) => {
  const what = 'terminal limits',
    body = record(value, what),
    keys = ['history_lines', 'replay_bytes', 'warm_terminals'] as const;
  optionalOf(body, 'physical_memory_bytes', what, isNumber, true);
  for (const group of ['defaults', 'effective', 'configured'] as const) {
    const values = record(body[group], what);
    for (const key of keys)
      if (group === 'configured') optionalOf(values, key, what, isNumber, true);
      else if (!isNumber(values[key])) invalid(what);
  }
  return body as unknown as TerminalLimits;
};

/* ---- Notifier plugins (HS2-DPBJJA) ---------------------------------------------------- */

const isSettingType: Check = (field) =>
  typeof field === 'string' && ['string', 'list', 'number', 'bool', 'choice', 'secret'].includes(field);
const parseNotifierSettingField = shape<NotifierSettingField>(
  'notifier setting',
  { key: isString, label: isString, type: isSettingType, required: isBoolean },
  { choices: isStringArray, help: isString },
);
const parseNotifierDescriptor = shape<NotifierDescriptor>('notifier', {
  id: isString,
  display_name: isString,
  description: isString,
  capabilities: (value) => isRecord(value) && isStringArray(value.formats) && isNumber(value.max_body_bytes),
  settings: listOf(parseNotifierSettingField.check),
  source: (value) => isRecord(value) && (value.kind === 'built_in' || value.kind === 'external'),
});
export const parseNotifierList = shape<NotifierList>('notifier list', {
  notifiers: listOf(parseNotifierDescriptor.check),
  load_errors: isStringArray,
});
const parseQuietHours = shape<NotificationQuietHours>(
  'quiet hours',
  { start: isString, end: isString },
  { time_zone: isString, utc_offset: isString, allow_errors: isBoolean },
);
export const parseNotificationChannel = shape<NotificationChannel>(
  'notification channel',
  { id: isString, notifier: isString, enabled: isBoolean, settings: isObject },
  { label: isString, plugin_digest: isString, quiet_hours: parseQuietHours.check, max_per_hour: isNumber },
);
const isSeverity: Check = (field) =>
  field === 'info' || field === 'success' || field === 'warning' || field === 'error';
const viewRef = shape<{ checkout: string; view: string }>('saved view', { checkout: isString, view: isString });
const parseRuleFilter = shape<NotificationRuleFilter>(
  'notification rule filter',
  {},
  {
    projects: isStringArray,
    tags: isStringArray,
    statuses: isStringArray,
    categories: isStringArray,
    priorities: isStringArray,
    min_severity: isSeverity,
    text: isString,
    views: listOf(viewRef.check),
  },
);
export const parseNotificationRule = shape<NotificationRule>(
  'notification rule',
  { id: isString, events: isStringArray, channels: isStringArray, enabled: isBoolean, cooldown_seconds: isNumber },
  { filter: parseRuleFilter.check },
);
export const parseNotificationProjectTiming = shape<NotificationProjectTiming>(
  'notification project timing',
  {},
  { grace_seconds: isNumber, idle_minutes: isNumber },
);
export const parseNotificationConfig = shape<NotificationConfig>(
  'notification config',
  {
    version: isNumber,
    channels: listOf(parseNotificationChannel.check),
    rules: listOf(parseNotificationRule.check),
  },
  { link_base: isString, project_activity: parseNotificationProjectTiming.check },
);
export const parseClientNotification: ResponseParser<ClientNotification> = (value) => {
  const what = 'notification';
  const body = record(value, what);
  for (const key of ['id', 'message', 'severity']) requiredString(body, key, what);
  for (const key of ['checkout', 'store', 'ticket', 'recipient', 'dedupe_key'])
    if (body[key] !== null && typeof body[key] !== 'string') invalid(what);
  if (typeof body.created_at_ms !== 'number' || !Number.isFinite(body.created_at_ms)) invalid(what);
  if (typeof body.acknowledged !== 'boolean') invalid(what);
  return body as unknown as ClientNotification;
};
export const parseClientNotifications: ResponseParser<ClientNotification[]> = (value) =>
  list(value, 'notifications', parseClientNotification);
export const parseNotificationDelivery = shape<NotificationDelivery>(
  'notification delivery',
  {
    id: isString,
    at: isString,
    event: isString,
    channel: isString,
    notifier: isString,
    outcome: (field) => field === 'delivered' || field === 'failed' || field === 'suppressed',
    attempts: isNumber,
    truncated: isBoolean,
    omitted_attachments: isNumber,
  },
  { rule: isString, error: isString, provider_id: isString, project: isString, ticket: isString },
);
export const parseNotificationChannelRemoval = shape<NotificationChannelRemoval>('notification channel removal', {
  removed: isBoolean,
  removed_rules: isStringArray,
  deleted_secrets: isStringArray,
});

export const parseTrashSettings = shape<TrashSettings>('trash settings', { trash_cleanup_days: isNumber });
const isSettingScope = (field: unknown): field is SettingScope =>
  field === 'global' || field === 'shared' || field === 'local';
/** Where a registered setting's value comes from (HS2-Y3D3SW). */
export const parseSettingProvenance: ResponseParser<SettingProvenance> = (value) => {
  const what = 'setting provenance',
    body = record(value, what);
  requiredString(body, 'key', what);
  if (!Array.isArray(body.scopes) || !body.scopes.every(isSettingScope) || !isSettingScope(body.default_scope))
    invalid(what);
  if (body.source !== null && !isSettingScope(body.source)) invalid(what);
  const layers = record(body.layers, what);
  for (const layer of ['global', 'shared', 'local']) if (!(layer in layers)) invalid(what);
  if (!('effective' in body)) invalid(what);
  return body as unknown as SettingProvenance;
};
export const parseSettingsProvenance: ResponseParser<{ settings: SettingProvenance[] }> = (value) => {
  const body = record(value, 'settings provenance');
  list(body.settings, 'settings provenance', parseSettingProvenance);
  return body as unknown as { settings: SettingProvenance[] };
};
/** The project time zone in effect (HS2-SZF152). */
const milestoneSearchSummary = shape<MilestoneSearchSummary>(
  'milestone',
  { id: isString, title: isString, state: isString, named: isBoolean },
  { due_on: isString, integration_branch: isString },
);
/** `GET /checkouts/{c}/milestones` as ticket search reads it (HS2-SV5CM3). */
export const parseMilestoneSearchListing = shape<MilestoneSearchListing>(
  'milestone listing',
  { registry: isBoolean, time_zone: isString, milestones: listOf(milestoneSearchSummary.check) },
  {},
);
const milestoneMember = shape('milestone member', {
  connection_id: isString,
  id: isString,
  slug: isString,
  title: isString,
});
const milestoneSignal = shape('milestone signal', {
  ticket: milestoneMember.check,
  code: isString,
  detail: isString,
});
const milestoneProgress = shape(
  'milestone progress',
  {
    members: isNumber,
    not_started: isNumber,
    started: isNumber,
    awaiting_ci: isNumber,
    finished: isNumber,
    dropped: isNumber,
    unavailable: isStringArray,
  },
  {},
  { completed: isNumber, verified: isNumber, percent: isNumber },
);
const milestoneRollup = shape(
  'milestone roll-up',
  {
    progress: milestoneProgress.check,
    risk: listOf(milestoneSignal.check),
    clarity: listOf(milestoneSignal.check),
    health: (value) =>
      ['done', 'dropped', 'off_track', 'at_risk', 'unclear', 'on_track'].some((state) => state === value),
    overdue: isBoolean,
    open_members: listOf(milestoneMember.check),
  },
  {},
  { due_at_ms: isNumber },
);
const milestoneSummary = shape<MilestoneSummary>(
  'milestone',
  {
    id: isString,
    title: isString,
    state: (value) => value === 'open' || value === 'closed' || value === 'conflicted' || value === 'unknown',
    named: isBoolean,
    duplicate: isBoolean,
    rollup: milestoneRollup.check,
  },
  {},
  {
    due_on: isString,
    integration_branch: isString,
    description: isString,
    closed_reason: (value) => value === 'completed' || value === 'not_planned',
    conflict: shape('milestone conflict', { file: isString, detail: isString }).check,
  },
);
const milestoneListing = shape<MilestoneListing>('milestone listing', {
  registry: isBoolean,
  time_zone: isString,
  milestones: listOf(milestoneSummary.check),
});
export const parseMilestoneListing: ResponseParser<MilestoneListing> = (value) => {
  const parsed = milestoneListing(value);
  const body = record(value, 'milestone listing');
  return body.registry_sync === undefined || body.registry_sync === null
    ? parsed
    : { ...parsed, registrySync: parseRegistrySync(body.registry_sync, 'milestone listing') };
};
const milestoneSettingsRow = shape<MilestoneSettingsListing['milestones'][number]>('milestone settings row', {
  id: isString,
  title: isString,
});
export const parseMilestoneSettingsListing = shape<MilestoneSettingsListing>('milestone settings listing', {
  milestones: listOf(milestoneSettingsRow.check),
  pinned_ids: listOf(isString),
});
export const parseMilestoneWrite = shape<MilestoneWrite>('milestone write', {
  milestone: milestoneSummary.check,
  changed: isBoolean,
  open_members: listOf(milestoneMember.check),
});
export const parseTimeZoneSettings: ResponseParser<TimeZoneSettings> = (value) => {
  const what = 'time zone settings',
    body = record(value, what);
  requiredString(body, 'time_zone', what);
  optionalOf(body, 'diagnostic', what, isString);
  return body as unknown as TimeZoneSettings;
};
export const parseTicketCreationSettings = shape<TicketCreationSettings>('ticket creation settings', {
  auto_group_new_tickets: isBoolean,
});
/** Project Settings › Automation (HS2-Q60S9A): `{"rules":[…]}` from `/automation-rules`. */
const isAutomationAction: Check = (value) =>
  isRecord(value) &&
  (value.mode === 'background' || value.mode === 'terminal') &&
  ((value.kind === 'instructions' && isString(value.instructions)) ||
    (value.kind === 'session' && isString(value.command_id)));
const automationRule = shape<AutomationRule>(
  'automation rule',
  { id: isString, name: isString, enabled: isBoolean, when: isString, action: isAutomationAction },
  {},
  { ai_tool: isString },
);
export const parseAutomationRules = shape<AutomationRules>('automation rules', {
  rules: listOf(automationRule.check),
});
/** Project Settings › Automation (HS2-FK6PBA): `{"rules":[…]}` from `/automation-built-ins`. */
const automationBuiltInRule = shape<AutomationBuiltInRule>(
  'built-in automation rule',
  { id: isString, name: isString, then: isString, when: isString, instructions: isString, enabled: isBoolean },
  {},
  { caution: isString },
);
export const parseAutomationBuiltIns = shape<AutomationBuiltIns>('built-in automation rules', {
  rules: listOf(automationBuiltInRule.check),
});
export const parseTrashPurgePreview = shape<TrashPurgePreview>('trash purge preview', {
  trash_cleanup_days: isNumber,
  purge_count: isNumber,
});

const isScheduleActionValue = (value: unknown) =>
  value === 'create_ticket' || value === 'new_ai_session' || value === 'reuse_or_new_ai_session';

export const parseCommandDefinition = shape<CommandDefinition>(
  'command',
  { id: isString, title: isString },
  {
    kind: isString,
    program: isString,
    args: isStringArray,
    group: isString,
    command: isString,
    prompt: isString,
    action: isScheduleActionValue,
    show_when_scheduled: isBoolean,
    cleanup: (value): value is NonNullable<CommandDefinition['cleanup']> =>
      value === 'none' || value === 'archive' || value === 'delete',
    cleanup_since: isString,
  },
  { job_key: isString },
);

export const parseCustomView = shape<CustomView>('view', { id: isString, name: isString, query: isString });

const parseCommandLaunch = shape<NonNullable<CommandRun['launch']>>(
  'command launch',
  { kind: (value) => value === 'shell' || value === 'ai' },
  { ticket_id: isString, ticket_slug: isString, tool: isString, terminal_id: isString, terminal_label: isString },
);

export const parseCommandRun = shape<CommandRun>(
  'command run',
  { id: isString, command_id: isString, state: isString, output: listOf(isObject) },
  {
    exit_code: isNumber,
    started_at: isString,
    launch: parseCommandLaunch.check,
    delivery_failure: isCommandDeliveryFailure,
  },
);

/** `POST /checkouts/{reference}/commands/{id}/ai-run` (HS2-17Y2EC). */
export const parseAiCommandRun = shape<AiCommandRun>(
  'AI command run',
  {
    action: isScheduleActionValue,
    delivery: (value) => value === 'queued' || value === 'started' || value === 'failed',
    ticket: parseFullTicket.check,
    run: parseCommandRun.check,
  },
  {},
  { reason: isString },
);

export const parsePollResponse = shape<PollResponse>(
  'change poll',
  {
    cursor: isNumber,
    events: listOf((event) => isRecord(event) && isString(event.kind)),
    overflow: isBoolean,
  },
  {},
  { epoch: isString },
);

/* ---- Project Type and Settings → Orchestration (HS2-W27N1D) ------------------------------- */

const oneOf =
  (...values: readonly string[]): Check =>
  (field) =>
    typeof field === 'string' && values.includes(field);
export const parseProjectTypeView = shape<ProjectTypeView>('project type', {
  project_type: oneOf('software', 'orchestration'),
  declared: isBoolean,
  active_projects: isNumber,
  changed: isBoolean,
});
const orchestrationDeclaration = shape<OrchestrationTargetDeclaration>(
  'orchestration target',
  { target_id: isString, state: oneOf('active', 'removed'), label: isString },
  {},
  { expected_repository_identity: isString, site_of: isString },
);
export const parseOrchestrationManifest = shape<OrchestrationManifest>('orchestration targets', {
  enabled: isBoolean,
  revision: isNullableString,
  targets: listOf(orchestrationDeclaration.check),
});
const orchestrationDestination: Check = (field) =>
  isRecord(field) &&
  isString(field.checkout_id) &&
  isString(field.checkout_authority) &&
  ((field.kind === 'local' && isString(field.server_id)) ||
    (field.kind === 'remote' && isString(field.registration_id) && isRecord(field.identity)));
export const parseOrchestrationBinding = shape<OrchestrationBinding>('orchestration binding', {
  revision: isNumber,
  destination: (field) => field === null || orchestrationDestination(field),
  checked_at_ms: isNullableNumber,
  confirmed_at_ms: isNullableNumber,
  last_failure: isNullableString,
  stale: isBoolean,
});
export const parseOrchestrationResolution = shape<OrchestrationResolution>('orchestration resolution', {
  declaration: orchestrationDeclaration.check,
  binding: parseOrchestrationBinding.check,
  state: oneOf(
    'unbound',
    'connecting',
    'reachable',
    'unreachable',
    'unauthorized',
    'source_missing',
    'identity_changed',
  ),
  reason: isNullableString,
  stale: isBoolean,
  usable: isBoolean,
});
/** HS2-E9VVQF: `POST …/orchestration/inspect`; only the fresh destination is read. */
export const parseOrchestrationInspection = shape<OrchestrationInspection>('orchestration inspection', {
  destination: orchestrationDestination,
  stale: isBoolean,
  usable: isBoolean,
});
export const parseOrchestrationProjectView = shape<OrchestrationProjectView>('orchestration project', {
  target_id: isString,
  label: isString,
  added: isBoolean,
  resolution: parseOrchestrationResolution.check,
});
export const parseHostedOrchestrationProjectChoice = shape<HostedOrchestrationProjectChoice>(
  'hosted project',
  { checkout_id: isString, name: isString, added: isBoolean },
  {},
  { target_id: isString, checkout_authority: isString },
);
export const parseRemovedOrchestrationProject = shape<RemovedOrchestrationProject>('removed project', {
  target_id: isString,
  unbound: isBoolean,
  removed: isBoolean,
});
const measured =
  (fields: readonly string[]): Check =>
  (field) =>
    isRecord(field) && fields.every((name) => isNullableNumber(field[name]));
/** HS2-ZY4Z4G: optional members are skipped by the server when unknown, never `null`. */
const capabilitiesShape = shape<OrchestrationCapabilities>(
  'machine capabilities',
  { os: isString, arch: isString },
  {},
  {
    os_version: isString,
    os_distribution: isString,
    cpu_model: isString,
    gpu: (field) =>
      isRecord(field) && isBoolean(field.present) && (field.vendors === undefined || isStringArray(field.vendors)),
    ai_tools: listOf(
      (tool) =>
        isRecord(tool) &&
        isString(tool.tool) &&
        (tool.version === undefined || isString(tool.version)) &&
        (tool.signed_in === undefined || isBoolean(tool.signed_in)),
    ),
    toolchains: listOf(
      (chain) =>
        isRecord(chain) &&
        isString(chain.name) &&
        isBoolean(chain.installed) &&
        (chain.version === undefined || isString(chain.version)),
    ),
  },
);
/** HS2-SHH7WW, HS2-D4G81Q: one site of a project, with its machine when it was read. */
const orchestrationSite = shape<OrchestrationSiteView>(
  'orchestration site',
  {
    target_id: isString,
    label: isString,
    project: isBoolean,
    destination: (field) => field === null || orchestrationDestination(field),
    confirmed_at_ms: isNullableNumber,
    last_failure: isNullableString,
    stale: isBoolean,
  },
  {},
  { capabilities: capabilitiesShape.check, capabilities_error: isString },
);
export const parseOrchestrationSites = shape<OrchestrationSitesView>('orchestration sites', {
  revision: isNullableString,
  projects: listOf(
    (project) =>
      isRecord(project) &&
      isString(project.project_id) &&
      isString(project.label) &&
      listOf(orchestrationSite.check)(project.sites),
  ),
});
const systemsCapacityFields = {
  sampled_at_ms: isNullableNumber,
  memory: measured(['free_mb', 'total_mb']),
  cpu: measured(['load_percent', 'logical_cpus']),
  disk: measured(['free_mb', 'total_mb']),
  tools: (field: unknown) =>
    field === null ||
    listOf((tool) => isRecord(tool) && isString(tool.tool) && isBoolean(tool.installed) && isBoolean(tool.configured))(
      field,
    ),
  sessions: (field: unknown) =>
    field === null ||
    listOf((session) => isRecord(session) && isString(session.session_id) && isBoolean(session.busy))(field),
};
const systemsCapacityOptional = {
  capabilities: capabilitiesShape.check,
  version: isString,
  // HS2-5H8R0N: the owner's placement limits; each one is absent when unset.
  owner_limits: (field: unknown) =>
    isRecord(field) &&
    ['max_sessions', 'min_free_ram_mb', 'max_cpu_percent', 'min_free_disk_mb'].every(
      (name) => field[name] === undefined || isNumber(field[name]),
    ),
};
export const parseSystemsMachineCapacity = shape<SystemsMachineCapacity>(
  'Systems machine capacity',
  systemsCapacityFields,
  {},
  systemsCapacityOptional,
);
export const parseOrchestrationCapacity = shape<OrchestrationCapacity>(
  'target capacity',
  {
    ...systemsCapacityFields,
    claims: (field) =>
      field === null ||
      listOf(
        (claim) =>
          isRecord(claim) && isString(claim.namespace) && isString(claim.resource) && isNumber(claim.expires_at_ms),
      )(field),
    claim_namespaces: isStringArray,
  },
  {},
  systemsCapacityOptional,
);
export const parseOrchestrationAdmission = shape<OrchestrationAdmission>('admission decision', {
  outcome: oneOf('accepted', 'reduced', 'refused'),
  tool: isString,
  requested: isNumber,
  admitted: isNumber,
  reason: isNullableString,
});
const toolCapacityRow = shape<OrchestrationToolCapacityRow>(
  'tool capacity row',
  {
    tool: isString,
    state: oneOf('available', 'limited', 'degraded', 'unknown'),
    verified: isBoolean,
    max_sessions: isNumber,
    weight: isNumber,
  },
  {},
  { account: isString, until_ms: isNumber, budget_cents_per_day: isNumber, spent_cents_today: isNumber },
);
export const parseOrchestrationToolCapacity = shape<OrchestrationToolCapacity>('tool capacity', {
  enabled: isBoolean,
  now_ms: isNumber,
  tools: listOf(toolCapacityRow.check),
});
export const parseOrchestrationSession = shape<OrchestrationSession>(
  'orchestration session',
  {
    session_id: isString,
    target_id: isString,
    tool: isString,
    state: oneOf('requested', 'running', 'stopped', 'failed', 'lost'),
    paused: isBoolean,
    created_at_ms: isNumber,
    updated_at_ms: isNumber,
  },
  {},
  {
    role: oneOf('worker', 'dispatcher', 'integrator'),
    owner: oneOf('orchestrator', 'human'),
    model: isString,
    run_id: isString,
    label: isString,
    hosted: (field) => isRecord(field) && isString(field.server_id) && isString(field.session_id),
  },
);
export const parseOrchestrationPolicyView = shape<OrchestrationPolicyView>('orchestration policy', {
  enabled: isBoolean,
  revision: isNullableString,
  policy: (field) => field === null || isObject(field),
});
/** HS2-TZJYKH: the policy after Start or Pause, and whether the default policy was saved with it. */
export const parseOrchestrationAutomaticSet = shape<OrchestrationAutomaticSet>('orchestration start or pause', {
  enabled: isBoolean,
  revision: isNullableString,
  policy: (field) => field === null || isObject(field),
  saved_default: isBoolean,
});

// HS2-JR20NM: bounded public Job data is checked before any recursive rendering.
const jobInteger: Check = (value) => typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
const jobId: Check = (value) => typeof value === 'string' && /^[0-9A-HJKMNP-TV-Z]{26}$/u.test(value);
const jobSteps: Check = (value) => {
  const seen = new Set<string>();
  const level = (items: unknown, depth: number): boolean =>
    Array.isArray(items) &&
    depth <= 8 &&
    items.every((item: unknown) => {
      const step = shape<JobStep>(
        'Job step',
        {
          id: isString,
          label: isString,
          status: oneOf('pending', 'active', 'succeeded', 'failed', 'cancelled', 'skipped'),
          weight: (weight) => jobInteger(weight) && Number(weight) > 0,
          children: Array.isArray,
        },
        { done: jobInteger, total: (total) => jobInteger(total) && Number(total) > 0, unit: isString },
      );
      if (!step.check(item)) return false;
      const parsed = step(item);
      if (!parsed.id || seen.has(parsed.id) || seen.size >= 512) return false;
      seen.add(parsed.id);
      if (parsed.done != null && parsed.total != null && parsed.done > parsed.total) return false;
      return parsed.children.length === 0 || level(parsed.children, depth + 1);
    });
  return level(value, 1);
};
export const parseJobView = shape<JobView>(
  'Job',
  {
    version: (value) => value === 1,
    id: jobId,
    checkout_id: isString,
    kind: shape<JobView['kind']>('Job kind', { family: oneOf('owned', 'watch', 'reported'), name: isString }).check,
    job_key: isString,
    title: isString,
    capabilities: shape<JobView['capabilities']>('Job capabilities', {
      cancel: isBoolean,
      retry: isBoolean,
      open_url: isBoolean,
    }).check,
    status: oneOf('queued', 'running', 'waiting', 'succeeded', 'failed', 'cancelled', 'lost'),
    liveness: oneOf('idle', 'live', 'stalled', 'finished'),
    created_ms: jobInteger,
    updated_ms: jobInteger,
    revision: jobInteger,
    steps: jobSteps,
    latest: valuesOf(isString),
    feed: shape<JobView['feed']>('Job feed bounds', { first_seq: jobInteger, next_seq: jobInteger }).check,
  },
  {
    ticket: ticketRef.check,
    url: isString,
    started_ms: jobInteger,
    finished_ms: jobInteger,
    cancel_requested_ms: jobInteger,
    cancel_failure: isString,
    stop_watching_requested_ms: jobInteger,
    outcome: shape<NonNullable<JobView['outcome']>>('Job outcome', { refs: valuesOf(isString) }, { summary: isString })
      .check,
    progress: shape<NonNullable<JobView['progress']>>('Job progress', {
      fraction: (value) => typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 1,
      indeterminate: isBoolean,
    }).check,
    eta: shape<NonNullable<JobView['eta']>>('Job ETA', {
      finish_at_ms: jobInteger,
      source: oneOf('producer', 'history'),
    }).check,
  },
);
// HS2-YT619Z: the command run/get/cancel routes return an owned Job or a legacy launch/run.
export const parseCommandExecution: ResponseParser<CommandExecution> = (value) =>
  isRecord(value) && ('kind' in value || 'job_key' in value) ? parseJobView(value) : parseCommandRun(value);

export const parseJobsPage = shape<JobsPage>('Jobs page', {
  checkout_id: isString,
  cursor: jobInteger,
  epoch: isString,
  jobs: listOf(parseJobView.check),
  unreadable: listOf(shape<JobsPage['unreadable'][number]>('unreadable Job', { id: isString, reason: isString }).check),
});
export const parseJobFeed = shape<JobFeedPage>(
  'Job feed',
  {
    cursor: jobInteger,
    entries: listOf(
      shape<JobFeedEntry>('Job feed entry', {
        seq: jobInteger,
        at_ms: jobInteger,
        stream: oneOf('out', 'err', 'info'),
        text: isString,
      }).check,
    ),
  },
  { gap: shape<NonNullable<JobFeedPage['gap']>>('Job feed gap', { from_seq: jobInteger, to_seq: jobInteger }).check },
);
