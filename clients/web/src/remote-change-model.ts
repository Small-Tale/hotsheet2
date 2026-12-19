import { formatRelativeTime } from './relative-time';
import type {
  RemoteChangeBinding,
  RemoteChangeBindingWrite,
  RemoteChangeConnection,
  RemoteChangeConnectionHealth,
  RemoteChangeList,
  RemoteChangePlugin,
  RemoteChangeSource,
  RemoteChangeTestReport,
} from './remote-change-response-schema';

/**
 * Project Settings › Remote changes (HS2-9DHKTF): pure helpers over the `/checkouts/{id}/remote-change`
 * answer and the dialog drafts. The workflow itself is the server's
 * (`hotsheet_notify::remote_change::workflow`, shared with `hotsheet-cli remote-change`).
 */

/** The host's latest-value topic for connection health and each source's last hint. */
export const REMOTE_CHANGE_HEALTH_TOPIC = 'remote-change-health';

/** The refs a binding follows when the Refs field is left empty: every branch, no tags. */
export const DEFAULT_REMOTE_CHANGE_REF = 'refs/heads/*';

type Tone = 'neutral' | 'success' | 'warning' | 'danger';

/** A connection's health as a badge: what the hub is doing with it now. */
export function remoteChangeHealthBadge(health: RemoteChangeConnectionHealth | undefined): {
  label: string;
  tone: Tone;
} {
  switch (health?.state) {
    case 'connected':
      return { label: 'Connected', tone: 'success' };
    case 'connecting':
      return { label: 'Connecting', tone: 'neutral' };
    case 'reconnecting':
      return { label: 'Reconnecting', tone: 'warning' };
    case 'auth_failed':
      return { label: 'Credential Refused', tone: 'danger' };
    case 'misconfigured':
      return { label: 'Misconfigured', tone: 'danger' };
    case 'idle':
    case undefined:
      return { label: 'Not Connected', tone: 'neutral' };
  }
}

/** The health in words, with its time: since when connected, or when the next retry is. */
export function remoteChangeHealthDetail(health: RemoteChangeConnectionHealth | undefined, now: number): string {
  switch (health?.state) {
    case 'connected':
      return health.since_ms === undefined ? 'Connected.' : `Connected ${formatRelativeTime(health.since_ms, now)}.`;
    case 'connecting':
      return 'Connecting.';
    case 'reconnecting':
      return health.retry_in_ms === undefined
        ? 'Connection lost; reconnecting.'
        : `Connection lost; retrying in ${Math.max(1, Math.round(health.retry_in_ms / 1000))} s.`;
    case 'auth_failed':
      return 'The service refused the credential. Replace it, then test the connection.';
    case 'misconfigured':
      return 'The connection’s settings cannot work. Check its settings and test it.';
    case 'idle':
    case undefined:
      return 'Not connected: nothing is bound to it.';
  }
}

export function remoteChangePluginLabel(plugins: readonly RemoteChangePlugin[], id: string): string {
  return plugins.find((plugin) => plugin.id === id)?.display_name ?? id;
}

/** The quiet line under a connection: plugin, credential state, settings and how many bindings use it. */
export function remoteChangeConnectionSummary(
  connection: RemoteChangeConnection,
  plugins: readonly RemoteChangePlugin[],
): string {
  const parts = [
    remoteChangePluginLabel(plugins, connection.plugin),
    connection.credential === 'stored'
      ? 'credential stored'
      : connection.credential === 'missing'
        ? 'no credential'
        : undefined,
    ...Object.entries(connection.settings).map(([key, value]) => `${key} ${value}`),
    connection.bindings.length === 0
      ? 'not bound'
      : connection.bindings.length === 1
        ? '1 binding'
        : `${String(connection.bindings.length)} bindings`,
  ];
  return parts.filter((part): part is string => Boolean(part)).join(' · ');
}

/** The test answer as one line: ready, or what failed and what fixes it. */
export function remoteChangeTestSummary(report: RemoteChangeTestReport): string {
  if (report.ok) return 'Ready: the service accepted the credential.';
  const parts = [report.error ?? 'The test failed.', ...(report.next_steps ?? []).map((step) => `Next: ${step}`)];
  return parts.join(' ');
}

/** This project's bindings, with the source each names, in the order the sources are offered. */
export function projectRemoteChangeBindings(
  list: RemoteChangeList | undefined,
): { binding: RemoteChangeBinding; source: RemoteChangeSource }[] {
  if (!list) return [];
  return list.sources_available.flatMap((source) =>
    list.bindings.filter((binding) => binding.source === source.source).map((binding) => ({ binding, source })),
  );
}

export function remoteChangeSourceLabel(source: RemoteChangeSource): string {
  return source.kind === 'code' ? `Code repository (${source.label})` : `Ticket store ${source.label}`;
}

/** A bound or bindable source by its label when this checkout offers it, else by its id. */
export function remoteChangeSourceName(list: RemoteChangeList | undefined, source: string): string {
  const offered = list?.sources_available.find((entry) => entry.source === source);
  return offered ? remoteChangeSourceLabel(offered) : source;
}

/** A plugin's help phrase as the start of a sentence. */
export function remoteChangeSentence(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** What a binding expects: the repository by name and/or id. */
export function remoteChangeRepositoryLabel(binding: RemoteChangeBinding): string {
  const { full_name: name, id } = binding.repository;
  if (name && id !== undefined) return `${name} (#${String(id)})`;
  return name ?? (id === undefined ? '' : `#${String(id)}`);
}

/** The quiet lines under a binding: what it follows, then what it last heard and checked. */
export function remoteChangeBindingSummary(
  binding: RemoteChangeBinding,
  source: RemoteChangeSource,
  lastEventMs: number | undefined,
  now: number,
): { follows: string; activity: string } {
  const follows = [
    binding.connection,
    `channel ${binding.channel}`,
    remoteChangeRepositoryLabel(binding),
    binding.refs.join(', '),
  ]
    .filter(Boolean)
    .join(' · ');
  const lastSync = source.last_sync_at ? Date.parse(source.last_sync_at) : Number.NaN;
  const activity = [
    lastEventMs === undefined ? 'No hint yet' : `Last hint ${formatRelativeTime(lastEventMs, now)}`,
    Number.isNaN(lastSync) ? undefined : `last synced ${formatRelativeTime(lastSync, now)}`,
  ]
    .filter(Boolean)
    .join(' · ');
  return { follows, activity };
}

/** The open dialog: add a connection, store or replace its credential, or bind a source. */
export type RemoteChangeDialogKind = 'add' | 'credential' | 'bind';

export interface RemoteChangeDraft {
  id: string;
  plugin: string;
  settings: Record<string, string>;
  source: string;
  connection: string;
  channel: string;
  repository: string;
  repositoryId: string;
  /** Comma- or space-separated; empty means {@link DEFAULT_REMOTE_CHANGE_REF}. */
  refs: string;
}

export function emptyRemoteChangeDraft(list?: RemoteChangeList): RemoteChangeDraft {
  const source = list?.sources_available[0];
  return {
    id: '',
    plugin: list?.plugins[0]?.id ?? '',
    settings: {},
    source: source?.source ?? '',
    connection: list?.connections[0]?.id ?? '',
    channel: '',
    repository: source?.repository ?? '',
    repositoryId: '',
    refs: '',
  };
}

const text = (form: FormData, name: string) => {
  const value = form.get(name);
  return typeof value === 'string' ? value.trim() : '';
};

/**
 * The dialog's fields as a draft; fields the form does not show keep the previous draft's values. The
 * credential field is never read here: it goes straight from the form to its write.
 */
export function remoteChangeDraftFromForm(
  form: FormData,
  previous: RemoteChangeDraft,
  list?: RemoteChangeList,
): RemoteChangeDraft {
  const next: RemoteChangeDraft = { ...previous, settings: { ...previous.settings } };
  if (form.has('remote-change-id')) next.id = text(form, 'remote-change-id');
  if (form.has('remote-change-plugin')) next.plugin = text(form, 'remote-change-plugin');
  const plugin = list?.plugins.find((entry) => entry.id === next.plugin);
  for (const setting of plugin?.settings ?? []) {
    const name = `remote-change-setting-${setting.key}`;
    if (form.has(name)) next.settings[setting.key] = text(form, name);
  }
  if (form.has('remote-change-source')) {
    const source = text(form, 'remote-change-source');
    // A new source suggests its own repository unless one was typed for the previous source.
    if (source !== previous.source) {
      const suggested = list?.sources_available.find((entry) => entry.source === previous.source)?.repository ?? '';
      if (previous.repository === suggested)
        next.repository = list?.sources_available.find((entry) => entry.source === source)?.repository ?? '';
    }
    next.source = source;
  }
  if (form.has('remote-change-connection')) next.connection = text(form, 'remote-change-connection');
  if (form.has('remote-change-channel')) next.channel = text(form, 'remote-change-channel');
  if (form.has('remote-change-repository') && next.source === previous.source)
    next.repository = text(form, 'remote-change-repository');
  if (form.has('remote-change-repository-id')) next.repositoryId = text(form, 'remote-change-repository-id');
  if (form.has('remote-change-refs')) next.refs = text(form, 'remote-change-refs');
  return next;
}

const ID = /^[a-z0-9][a-z0-9_-]{0,47}$/;
const REPOSITORY = /^[A-Za-z0-9._-]{1,100}\/[A-Za-z0-9._-]{1,100}$/;

export function remoteChangeRefs(draft: RemoteChangeDraft): string[] {
  return draft.refs.split(/[\s,]+/).filter(Boolean);
}

/** Why the dialog cannot submit yet, or undefined. The server checks everything again. */
export function remoteChangeDraftProblem(
  dialog: RemoteChangeDialogKind,
  draft: RemoteChangeDraft,
  list?: RemoteChangeList,
): string | undefined {
  if (dialog === 'add') {
    if (!ID.test(draft.id)) return 'An ID is 1-48 characters of a-z, 0-9, “-” or “_”, starting with a letter or digit.';
    const plugin = list?.plugins.find((entry) => entry.id === draft.plugin);
    if (!plugin) return 'Choose a service.';
    const missing = plugin.settings.find((setting) => setting.required && !draft.settings[setting.key]);
    if (missing) return `Enter the ${missing.label}.`;
    return undefined;
  }
  if (dialog === 'bind') {
    if (!draft.source) return 'Choose a source.';
    if (!draft.connection) return 'Add a connection first.';
    if (!draft.channel || draft.channel.length > 128 || /\s/.test(draft.channel))
      return 'A channel is 1-128 characters without spaces.';
    if (!draft.repository && !draft.repositoryId) return 'Enter the repository the source expects, as owner/name.';
    if (draft.repository && !REPOSITORY.test(draft.repository)) return 'Write the repository as owner/name.';
    if (draft.repositoryId && !/^\d{1,19}$/.test(draft.repositoryId)) return 'A repository ID is a number.';
    const refs = remoteChangeRefs(draft);
    if (refs.length > 16) return 'A binding follows at most 16 refs.';
    const bad = refs.find((ref) => !ref.startsWith('refs/') || ref.slice(0, -1).includes('*'));
    if (bad) return `“${bad}” must start with refs/ and may end in one “*”.`;
    return undefined;
  }
  return undefined;
}

/** The connection write a submitted Add Connection draft sends. Empty settings are left out. */
export function remoteChangeConnectionWrite(
  draft: RemoteChangeDraft,
  list?: RemoteChangeList,
): { plugin: string; settings: Record<string, string> } {
  const settings: Record<string, string> = {};
  const plugin = list?.plugins.find((entry) => entry.id === draft.plugin);
  for (const setting of plugin?.settings ?? []) {
    const value = draft.settings[setting.key];
    if (value) settings[setting.key] = value;
  }
  return { plugin: draft.plugin, settings };
}

/** The binding write a submitted Bind Source draft sends. */
export function remoteChangeBindingWrite(draft: RemoteChangeDraft): RemoteChangeBindingWrite {
  const refs = remoteChangeRefs(draft);
  return {
    source: draft.source,
    connection: draft.connection,
    channel: draft.channel,
    ...(draft.repository ? { repository: draft.repository } : {}),
    ...(draft.repositoryId ? { repository_id: Number(draft.repositoryId) } : {}),
    refs: refs.length > 0 ? refs : [DEFAULT_REMOTE_CHANGE_REF],
  };
}
