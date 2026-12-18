import * as z from 'zod/v3';

/**
 * HS2-VXGJTD: the `/checkouts/{id}/resource-claim-backends` wire shapes (docs/contracts/v1/openapi.yaml,
 * docs/36-resource-claims.md §36.13). No shape carries key material: a configuration names its
 * credential-store account, and a test reports only whether a key is present.
 */
const scope = z.enum(['machine', 'project']);
const kind = z.enum(['local', 'git_ref', 'external', 'upstash_redis']);
const change = z.enum(['created', 'updated', 'unchanged', 'removed', 'absent']);

export const claimBackendConfigurationSchema = z.object({
  scope,
  id: z.string(),
  kind,
  settings: z.record(z.string()),
  credential: z.string().nullable(),
  offline: z.enum(['fail_closed', 'provisional']),
  bindings: z.array(z.string()),
});

export const claimNamespaceBindingSchema = z.object({ namespace: z.string(), configuration: z.string() });
export const claimSourceBindingSchema = z.object({ source: z.string(), configuration: z.string() });

export const claimBackendScopeSchema = z.object({
  scope,
  configurations: z.array(claimBackendConfigurationSchema),
  namespaces: z.array(claimNamespaceBindingSchema),
  sources: z.array(claimSourceBindingSchema),
});

export const claimBackendSourceChoiceSchema = z.object({
  source: z.string(),
  provider: z.string(),
  connection_id: z.string(),
  shared: z.boolean(),
});

export const claimBackendListSchema = z.object({
  scopes: z.array(claimBackendScopeSchema),
  sources_available: z.array(claimBackendSourceChoiceSchema).optional(),
});

export const claimBackendTestReportSchema = z.object({
  configuration: z.string(),
  kind,
  ok: z.boolean(),
  reachable: z.boolean(),
  key_present: z.boolean().optional(),
  error: z.string().optional(),
  next_steps: z.array(z.string()).optional(),
});

export const claimBackendChangeSchema = z.object({
  change,
  id: z.string().optional(),
  configuration: z.string().optional(),
  namespace: z.string().optional(),
  source: z.string().optional(),
});

export const claimBackendKeyStatusSchema = z.object({
  status: z.enum(['ready', 'kept', 'skipped', 'unavailable']),
  change: change.optional(),
  error: z.string().optional(),
});

export const claimBackendWriteResultSchema = z.object({
  change,
  configuration: claimBackendConfigurationSchema,
  key: claimBackendKeyStatusSchema.nullable(),
  plugin: z.record(z.unknown()).nullable(),
  next_steps: z.array(z.string()),
});

export type ClaimBackendScopeName = z.infer<typeof scope>;
export type ClaimBackendKind = z.infer<typeof kind>;
export type ClaimBackendConfiguration = z.infer<typeof claimBackendConfigurationSchema>;
export type ClaimBackendScope = z.infer<typeof claimBackendScopeSchema>;
export type ClaimBackendSourceChoice = z.infer<typeof claimBackendSourceChoiceSchema>;
export type ClaimBackendList = z.infer<typeof claimBackendListSchema>;
export type ClaimBackendTestReport = z.infer<typeof claimBackendTestReportSchema>;
export type ClaimBackendChange = z.infer<typeof claimBackendChangeSchema>;
export type ClaimBackendWriteResult = z.infer<typeof claimBackendWriteResultSchema>;

/** `PUT .../configurations/{id}`: the fields of `resource backend add`. */
export interface ClaimBackendWrite {
  kind: string;
  settings: Record<string, string>;
  credential: boolean;
  offline?: string;
}
