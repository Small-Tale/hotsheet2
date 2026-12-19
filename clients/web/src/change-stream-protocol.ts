/** Default replay long-poll window used by the browser and worker clients. */
export const CHANGE_POLL_DEFAULT_TIMEOUT_MS = 25_000;
/** Maximum wait accepted by native `/ws/poll` and the bridge (HS2-DETC2H). */
export const CHANGE_POLL_MAX_TIMEOUT_MS = 55_000;

/** Project-relative replay poll. The caller owns its timeout and cancellation. */
export function changePollPath(client: string, since: number | undefined, timeoutMs: number): string {
  return `/ws/poll?timeout_ms=${timeoutMs}${since === undefined ? '' : `&since=${since}`}&client=${encodeURIComponent(client)}`;
}

/**
 * Every change-event kind the server emits (HS2-BMG3CP). The change-event schema's
 * `$defs/known_kind` owns this list; `change-stream-protocol.test.ts` and the server's
 * `change_contract.rs` pin both mirrors to it. Unknown kinds can still arrive from a newer
 * server and must be ignored.
 */
export const CHANGE_EVENT_KINDS = [
  'activity',
  'advisory_claim_changed',
  'announce',
  'assigned',
  'assignment',
  'attachment_added',
  'attachment_annotations_updated',
  'attachment_markup_updated',
  'attachment_metadata_updated',
  'attachment_removed',
  'attachment_renamed',
  'automation_changed',
  'browser_grants',
  'changed',
  'claimed',
  'closed',
  'code_plugins_changed',
  'code_refs_changed',
  'command_schedules_updated',
  'command_updated',
  'coordination_pool_changed',
  'created',
  'deleted',
  'development_strategy_changed',
  'drive_provider_usage',
  'drive_updated',
  'feature_settings',
  'group_registry_changed',
  'group_registry_sync',
  'host_health',
  'jobs_changed',
  'live_state',
  'mcp_presence',
  'milestone_registry_sync',
  'milestone_risk_changed',
  'milestones_changed',
  'moved',
  'note_added',
  'notification',
  'notification_acknowledged',
  'orchestration_changed',
  'orchestration_session',
  'pairing_requests',
  'permission_asked',
  'permission_resolved',
  'permission_rules_changed',
  'process_claim_changed',
  'provider_usage',
  'pull_request_changed',
  'released',
  'renewed',
  'repository_changed',
  'repository_size',
  'site_handoff_push',
  'standby_settings',
  'target_store_changed',
  'terminal_ai_connection',
  'terminal_exited',
  'terminal_feedback_primary',
  'terminal_halted',
  'terminal_hook_report',
  'terminal_orchestrator',
  'terminal_provider_usage',
  'terminal_question',
  'terminal_renamed',
  'ticket_store_sync',
  'tool_capacity',
  'turn_event',
  'updated',
  'views_updated',
  'withheld',
] as const;
/** A change-event kind named by the contract. */
export type ChangeEventKind = (typeof CHANGE_EVENT_KINDS)[number];

/** Message type the page and SharedWorker exchange to prove each other alive (HS2-0WJ4W6). */
export const CHANGE_STREAM_HEARTBEAT_TYPE = 'heartbeat';
/** How often a page pings its SharedWorker (HS2-0WJ4W6). */
export const CHANGE_STREAM_HEARTBEAT_INTERVAL_MS = 20_000;
/**
 * How long either side waits past the last heartbeat before treating the other as gone (HS2-0WJ4W6).
 * The page reports an error, and the worker's sweep disposes the port, only once the age exceeds it.
 */
export const CHANGE_STREAM_HEARTBEAT_IDLE_MS = 90_000;
