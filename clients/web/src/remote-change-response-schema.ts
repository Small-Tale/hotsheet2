import * as z from 'zod/v3';

/**
 * HS2-9DHKTF: the `/checkouts/{id}/remote-change` wire shapes (docs/contracts/v1/openapi.yaml,
 * docs/37-remote-change-notifications.md §37.6). No shape carries a credential: a connection's
 * `credential` reads `stored` or `missing`, and the credential write answers only its change.
 */
const change = z.enum(['created', 'updated', 'unchanged', 'removed', 'absent']);

export const remoteChangeSettingSpecSchema = z.object({
  key: z.string(),
  label: z.string(),
  required: z.boolean(),
  help: z.string(),
});

export const remoteChangePluginSchema = z.object({
  id: z.string(),
  display_name: z.string(),
  contract: z.number(),
  settings: z.array(remoteChangeSettingSpecSchema),
  credential: z.boolean(),
  credential_help: z.string(),
});

export const remoteChangeRepositorySchema = z.object({
  id: z.number().optional(),
  full_name: z.string().optional(),
});

export const remoteChangeBindingSchema = z.object({
  source: z.string(),
  connection: z.string(),
  channel: z.string(),
  repository: remoteChangeRepositorySchema,
  refs: z.array(z.string()),
});

export const remoteChangeConnectionSchema = z.object({
  id: z.string(),
  plugin: z.string(),
  settings: z.record(z.string()),
  credential: z.enum(['stored', 'missing']).nullable(),
  bindings: z.array(remoteChangeBindingSchema),
});

export const remoteChangeSourceSchema = z.object({
  source: z.string(),
  kind: z.enum(['code', 'store']),
  label: z.string(),
  connection_id: z.string().optional(),
  repository: z.string().nullable(),
  last_sync_at: z.string().nullable().optional(),
});

export const remoteChangeConnectionHealthSchema = z.object({
  state: z.enum(['idle', 'connecting', 'connected', 'reconnecting', 'auth_failed', 'misconfigured']),
  since_ms: z.number().optional(),
  retry_in_ms: z.number().optional(),
});

export const remoteChangeHealthSchema = z.object({
  connections: z.record(remoteChangeConnectionHealthSchema),
  sources: z.record(z.object({ last_event_ms: z.number() })).default({}),
});

export const remoteChangeListSchema = z.object({
  plugins: z.array(remoteChangePluginSchema),
  connections: z.array(remoteChangeConnectionSchema),
  bindings: z.array(remoteChangeBindingSchema),
  sources_available: z.array(remoteChangeSourceSchema),
  health: remoteChangeHealthSchema,
});

export const remoteChangeTestReportSchema = z.object({
  connection: z.string(),
  ok: z.boolean(),
  code: z.string().optional(),
  error: z.string().optional(),
  next_steps: z.array(z.string()).optional(),
});

export const remoteChangeChangeSchema = z.object({
  change,
  connection: z.string().optional(),
  source: z.string().optional(),
  channel: z.string().optional(),
  next_steps: z.array(z.string()).optional(),
});

export type RemoteChangePlugin = z.infer<typeof remoteChangePluginSchema>;
export type RemoteChangeBinding = z.infer<typeof remoteChangeBindingSchema>;
export type RemoteChangeConnection = z.infer<typeof remoteChangeConnectionSchema>;
export type RemoteChangeSource = z.infer<typeof remoteChangeSourceSchema>;
export type RemoteChangeConnectionHealth = z.infer<typeof remoteChangeConnectionHealthSchema>;
export type RemoteChangeHealth = z.infer<typeof remoteChangeHealthSchema>;
export type RemoteChangeList = z.infer<typeof remoteChangeListSchema>;
export type RemoteChangeTestReport = z.infer<typeof remoteChangeTestReportSchema>;
export type RemoteChangeChange = z.infer<typeof remoteChangeChangeSchema>;

/** `PUT .../bindings`: the fields of `remote-change bind`. */
export interface RemoteChangeBindingWrite {
  source: string;
  connection: string;
  channel: string;
  repository?: string;
  repository_id?: number;
  refs: string[];
}

/** `DELETE .../bindings`: a binding's identity. */
export type RemoteChangeBindingKey = Pick<RemoteChangeBinding, 'source' | 'connection' | 'channel'>;
