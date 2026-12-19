import type {
  ClaimBackendConfiguration,
  ClaimBackendKind,
  ClaimBackendList,
  ClaimBackendScope,
  ClaimBackendScopeName,
  ClaimBackendTestReport,
  ClaimBackendWrite,
} from './claim-backends-response-schema';

/**
 * Project Settings › Claim backends (HS2-VXGJTD): pure helpers over the
 * `/checkouts/{id}/resource-claim-backends` answer and the dialog drafts. The workflow itself is the
 * server's (`hotsheet_resource_claims::admin`, shared with `hotsheet-cli resource backend`).
 */

/** The kinds a person can add, in the order the Kind select offers them. */
export const CLAIM_BACKEND_KINDS = [
  { value: 'local', label: 'Local' },
  { value: 'git-ref', label: 'Git Ref' },
  { value: 'upstash-redis', label: 'Upstash Redis' },
  { value: 'external', label: 'External Plugin' },
] as const;
export type ClaimBackendDraftKind = (typeof CLAIM_BACKEND_KINDS)[number]['value'];

/** Each kind's non-secret setting fields (docs/36 §36.13), as dialog fields. */
export const CLAIM_BACKEND_SETTING_FIELDS: Record<
  ClaimBackendDraftKind,
  readonly { key: string; label: string; placeholder?: string; required?: boolean }[]
> = {
  local: [],
  'git-ref': [
    { key: 'remote', label: 'Remote', placeholder: 'origin' },
    { key: 'repository', label: 'Repository', placeholder: 'The project folder' },
  ],
  'upstash-redis': [
    { key: 'url', label: 'REST URL', placeholder: 'https://example.upstash.io', required: true },
    { key: 'prefix', label: 'Key Prefix', placeholder: 'hs2rc' },
  ],
  external: [{ key: 'plugin', label: 'Plugin', required: true }],
};

/**
 * Whether a kind offers When Unreachable (`docs/36` §36.7): Git Ref (HS2-1SXBK9) and External Plugin
 * (HS2-NYXQ3Y) can take provisional claims; Local is never offline and Upstash Redis fails closed.
 */
export function claimBackendTakesProvisional(kind: ClaimBackendDraftKind): boolean {
  return kind === 'git-ref' || kind === 'external';
}

const KIND_LABELS: Record<ClaimBackendKind, string> = {
  local: 'Local',
  git_ref: 'Git Ref',
  upstash_redis: 'Upstash Redis',
  external: 'External Plugin',
};

export function claimBackendKindLabel(kind: ClaimBackendKind): string {
  return KIND_LABELS[kind];
}

export function claimBackendScopeLabel(scope: ClaimBackendScopeName): string {
  return scope === 'project' ? 'This Project' : 'This Machine';
}

/** The quiet line under a configuration: kind, settings, offline policy, key account, and bindings. */
export function claimBackendSummary(configuration: ClaimBackendConfiguration): string {
  const settings = Object.entries(configuration.settings).map(([key, value]) => `${key} ${value}`);
  const parts = [
    claimBackendKindLabel(configuration.kind),
    ...settings,
    configuration.offline === 'provisional' ? 'provisional when offline' : undefined,
    configuration.credential ? `key in ${configuration.credential}` : undefined,
    configuration.bindings.length === 0
      ? 'not bound'
      : `bound to ${configuration.bindings.map((binding) => binding.replace(/^project /, '')).join(', ')}`,
  ];
  return parts.filter((part): part is string => Boolean(part)).join(' · ');
}

/** The test answer as one line: ready, or what is missing. */
export function claimBackendTestSummary(report: ClaimBackendTestReport): string {
  if (report.ok) return report.key_present ? 'Ready: reachable, key present.' : 'Ready: reachable.';
  const problems = [
    report.reachable ? undefined : 'Not reachable.',
    report.key_present === false ? 'No key on this machine.' : undefined,
    report.error,
    ...(report.next_steps ?? []).map((step) => `Next: ${step}`),
  ];
  return problems.filter((part): part is string => Boolean(part)).join(' ');
}

/** A scope by name, or an empty one when the answer omits it. */
export function claimBackendScope(list: ClaimBackendList | undefined, name: ClaimBackendScopeName): ClaimBackendScope {
  return (
    list?.scopes.find((scope) => scope.scope === name) ?? {
      scope: name,
      configurations: [],
      namespaces: [],
      sources: [],
    }
  );
}

/** Every configuration a binding written in `scope` may name: the project's sees both scopes. */
export function claimBackendChoices(list: ClaimBackendList | undefined, scope: ClaimBackendScopeName): string[] {
  const names = [
    ...(scope === 'project' ? claimBackendScope(list, 'project').configurations : []),
    ...claimBackendScope(list, 'machine').configurations,
  ].map((configuration) => configuration.id);
  return [...new Set(names)];
}

/** Every bound source either scope names, for "Same Configuration As". */
export function boundClaimSources(list: ClaimBackendList | undefined): string[] {
  return [
    ...new Set(
      [...claimBackendScope(list, 'project').sources, ...claimBackendScope(list, 'machine').sources].map(
        (binding) => binding.source,
      ),
    ),
  ];
}

/** The open dialog: add a configuration, bind a namespace or source, or import a key. */
export type ClaimBackendDialogKind = 'add' | 'bind-namespace' | 'bind-source' | 'import-key';

export interface ClaimBackendDraft {
  scope: ClaimBackendScopeName;
  id: string;
  kind: ClaimBackendDraftKind;
  settings: Record<string, string>;
  credential: boolean;
  provisional: boolean;
  namespace: string;
  source: string;
  /** `backend:<id>` or `like:<source>`. */
  target: string;
}

export function emptyClaimBackendDraft(): ClaimBackendDraft {
  return {
    scope: 'project',
    id: '',
    kind: 'local',
    settings: {},
    credential: false,
    provisional: false,
    namespace: '',
    source: '',
    target: '',
  };
}

const text = (form: FormData, name: string) => {
  const value = form.get(name);
  return typeof value === 'string' ? value.trim() : '';
};

function isKind(value: string): value is ClaimBackendDraftKind {
  return CLAIM_BACKEND_KINDS.some((kind) => kind.value === value);
}

/** The dialog's fields as a draft; fields the form does not show keep the previous draft's values. */
export function claimBackendDraftFromForm(form: FormData, previous: ClaimBackendDraft): ClaimBackendDraft {
  const kind = text(form, 'claim-backend-kind');
  const next: ClaimBackendDraft = { ...previous, settings: { ...previous.settings } };
  if (form.has('claim-backend-scope'))
    next.scope = text(form, 'claim-backend-scope') === 'machine' ? 'machine' : 'project';
  if (form.has('claim-backend-id')) next.id = text(form, 'claim-backend-id');
  if (isKind(kind)) next.kind = kind;
  for (const field of CLAIM_BACKEND_SETTING_FIELDS[next.kind]) {
    const name = `claim-backend-setting-${field.key}`;
    if (form.has(name)) next.settings[field.key] = text(form, name);
  }
  if (form.has('claim-backend-key')) next.credential = text(form, 'claim-backend-key') === 'keyed';
  if (form.has('claim-backend-offline')) next.provisional = text(form, 'claim-backend-offline') === 'provisional';
  if (form.has('claim-backend-namespace')) next.namespace = text(form, 'claim-backend-namespace');
  if (form.has('claim-backend-source')) next.source = text(form, 'claim-backend-source');
  if (form.has('claim-backend-target')) next.target = text(form, 'claim-backend-target');
  return next;
}

const ID = /^[a-z0-9][a-z0-9._-]{0,63}$/;

/** Why the dialog cannot submit yet, or undefined. The server checks everything again. */
export function claimBackendDraftProblem(dialog: ClaimBackendDialogKind, draft: ClaimBackendDraft): string | undefined {
  if (dialog === 'add') {
    if (!ID.test(draft.id) || draft.id.includes('..'))
      return 'An ID is 1-64 characters of a-z, 0-9, “.”, “_” or “-”, starting with a letter or digit.';
    const missing = CLAIM_BACKEND_SETTING_FIELDS[draft.kind].find(
      (field) => field.required && !draft.settings[field.key],
    );
    if (missing) return `Enter the ${missing.label}.`;
    return undefined;
  }
  if (dialog === 'bind-namespace') {
    if (!ID.test(draft.namespace) || draft.namespace.includes('..'))
      return 'A namespace is 1-64 characters of a-z, 0-9, “.”, “_” or “-”, starting with a letter or digit.';
    if (!draft.target) return 'Choose a backend.';
    return undefined;
  }
  if (dialog === 'bind-source') {
    if (!draft.source) return 'Choose a source.';
    if (!draft.target) return 'Choose a backend or a source to match.';
    return undefined;
  }
  return undefined;
}

/** The configuration write a submitted Add Backend draft sends. Empty settings are left out. */
export function claimBackendWriteFromDraft(draft: ClaimBackendDraft): ClaimBackendWrite {
  const settings: Record<string, string> = {};
  for (const field of CLAIM_BACKEND_SETTING_FIELDS[draft.kind]) {
    const value = draft.settings[field.key];
    if (value) settings[field.key] = value;
  }
  return {
    kind: draft.kind,
    settings,
    credential: draft.credential,
    ...(claimBackendTakesProvisional(draft.kind) && draft.provisional ? { offline: 'provisional' } : {}),
  };
}

/** A source binding's body: `{configuration}` or `{like}`. */
export function claimSourceTarget(target: string): { configuration: string } | { like: string } | undefined {
  if (target.startsWith('backend:') && target.length > 'backend:'.length)
    return { configuration: target.slice('backend:'.length) };
  if (target.startsWith('like:') && target.length > 'like:'.length) return { like: target.slice('like:'.length) };
  return undefined;
}
