import { signal } from 'kerfjs';

import type { ConfirmationOptions } from '../confirmation';
import { errorText } from '../json-value';
import type { RealtimeChannel } from '../realtime-channel';
import {
  emptyRemoteChangeDraft,
  REMOTE_CHANGE_HEALTH_TOPIC,
  remoteChangeBindingWrite,
  remoteChangeConnectionWrite,
  type RemoteChangeDialogKind,
  type RemoteChangeDraft,
  remoteChangeDraftFromForm,
  remoteChangeDraftProblem,
  remoteChangeSourceName,
} from '../remote-change-model';
import {
  type RemoteChangeBindingKey,
  type RemoteChangeBindingWrite,
  type RemoteChangeChange,
  type RemoteChangeHealth,
  remoteChangeHealthSchema,
  type RemoteChangeList,
  type RemoteChangeTestReport,
} from '../remote-change-response-schema';

/** The server calls Settings › Remote changes makes for one project (`Api`'s remote-change methods). */
export interface RemoteChangeTransport {
  remoteChange(checkoutId: string): Promise<RemoteChangeList>;
  putRemoteChangeConnection(
    checkoutId: string,
    id: string,
    write: { plugin: string; settings: Record<string, string> },
  ): Promise<RemoteChangeChange>;
  removeRemoteChangeConnection(checkoutId: string, id: string): Promise<RemoteChangeChange>;
  putRemoteChangeCredential(checkoutId: string, id: string, value: string): Promise<RemoteChangeChange>;
  testRemoteChangeConnection(checkoutId: string, id: string): Promise<RemoteChangeTestReport>;
  bindRemoteChange(checkoutId: string, write: RemoteChangeBindingWrite): Promise<RemoteChangeChange>;
  unbindRemoteChange(checkoutId: string, key: RemoteChangeBindingKey): Promise<RemoteChangeChange>;
}

/** One project's Remote changes page. */
export interface RemoteChangeSettingsView {
  /** Undefined until the first read answers. */
  list?: RemoteChangeList;
  /** The newest health the host pushed, which replaces the read's. */
  health?: RemoteChangeHealth;
  error?: string;
  failed?: 'read' | 'write';
  /** Connections or bindings with an action running: `connection:<id>` or `binding:<source> <connection> <channel>`. */
  busy?: readonly string[];
  /** The latest test answer per connection id. */
  tests?: Readonly<Partial<Record<string, RemoteChangeTestReport>>>;
}

/** The open dialog. The credential is never part of it: it is read from the form once, on submit. */
export interface RemoteChangeDialogState {
  projectId: string;
  kind: RemoteChangeDialogKind;
  /** Increments per open, so fields never show a previous session's values. */
  session: number;
  draft: RemoteChangeDraft;
  /** The connection a credential write targets, and whether it already has one. */
  connection?: string;
  replacing?: boolean;
  busy?: boolean;
  error?: string;
}

type ControllerProject = { id: string };

export interface RemoteChangeSettingsDependencies<P extends ControllerProject> {
  project: () => P | undefined;
  transport: (project: P) => RemoteChangeTransport;
  confirm: (options: ConfirmationOptions) => Promise<boolean>;
  notify?: (message: string) => void;
}

export const remoteChangeConnectionBusyKey = (id: string) => `connection:${id}`;
export const remoteChangeBindingBusyKey = (key: RemoteChangeBindingKey) =>
  `binding:${key.source} ${key.connection} ${key.channel}`;

/** The credential field's name; its value is never stored in a draft, signal or the browser. */
export const REMOTE_CHANGE_CREDENTIAL_FIELD = 'remote-change-credential';

/**
 * Project Settings › Remote changes (HS2-9DHKTF): this machine's remote-change connections and this
 * project's bindings through `/checkouts/{id}/remote-change`, the same workflow as
 * `hotsheet-cli remote-change`. Reads keep only the newest answer per project; each write rereads the
 * list. Dialogs write only on submit, never while typing (HS2-RE1PS6). Connection health and each
 * source's last hint follow the host channel's latest value, never a timer.
 */
export function createRemoteChangeSettings<P extends ControllerProject>(
  dependencies: RemoteChangeSettingsDependencies<P>,
) {
  const { project, transport, confirm, notify } = dependencies;
  const views = signal<Record<string, RemoteChangeSettingsView>>({});
  const dialog = signal<RemoteChangeDialogState | undefined>(undefined);
  const latestRead = new Map<string, number>();
  let session = 0;

  const view = (projectId: string): RemoteChangeSettingsView => views.value[projectId] ?? {};
  function patch(projectId: string, next: Partial<RemoteChangeSettingsView>): void {
    views.value = { ...views.value, [projectId]: { ...view(projectId), ...next } };
  }

  function refresh(current = project()): Promise<void> {
    if (!current) return Promise.resolve();
    const version = (latestRead.get(current.id) ?? 0) + 1;
    latestRead.set(current.id, version);
    return transport(current)
      .remoteChange(current.id)
      .then((list) => {
        if (latestRead.get(current.id) !== version) return;
        const { failed } = view(current.id);
        patch(current.id, {
          list,
          health: list.health,
          ...(failed === 'read' ? { error: undefined, failed: undefined } : {}),
        });
      })
      .catch((reason: unknown) => {
        if (latestRead.get(current.id) !== version) return;
        patch(current.id, { error: errorText(reason), failed: 'read' });
      });
  }

  /**
   * Follow the host's pushed health for `projectId` while its page shows; returns the unsubscribe. A
   * reset (a restarted server or a gap) rereads the list, which carries the health too.
   */
  function followHealth(
    projectId: string,
    channel: Pick<RealtimeChannel, 'subscribe'>,
    onReset?: () => void,
  ): () => void {
    return channel.subscribe(REMOTE_CHANGE_HEALTH_TOPIC, {
      onLatest: ({ data }) => {
        const parsed = remoteChangeHealthSchema.safeParse(data);
        if (parsed.success) patch(projectId, { health: parsed.data });
      },
      ...(onReset ? { onReset } : {}),
    });
  }

  /** Run one row action, then reread; a refusal stays on the page and in a toast. */
  async function act<T>(key: string, run: (api: RemoteChangeTransport, current: P) => Promise<T>, done: string) {
    const current = project();
    if (!current || view(current.id).busy?.includes(key)) return undefined;
    patch(current.id, { busy: [...(view(current.id).busy ?? []), key], error: undefined, failed: undefined });
    try {
      const answer = await run(transport(current), current);
      notify?.(done);
      return answer;
    } catch (reason) {
      const message = errorText(reason);
      patch(current.id, { error: message, failed: 'write' });
      notify?.(message);
      return undefined;
    } finally {
      patch(current.id, { busy: (view(current.id).busy ?? []).filter((entry) => entry !== key) });
      await refresh(current);
    }
  }

  async function test(id: string): Promise<void> {
    const current = project();
    if (!current) return;
    const report = await act(
      remoteChangeConnectionBusyKey(id),
      (api, open) => api.testRemoteChangeConnection(open.id, id),
      `Tested ${id}.`,
    );
    if (report) patch(current.id, { tests: { ...view(current.id).tests, [id]: report } });
  }

  async function remove(id: string): Promise<boolean> {
    const confirmed = await confirm({
      title: `Remove “${id}”?`,
      message:
        'Every project on this machine stops using this connection, and its credential is deleted from the credential store.',
      confirmLabel: 'Remove Connection',
      tone: 'danger',
    });
    if (!confirmed) return false;
    const done = await act(
      remoteChangeConnectionBusyKey(id),
      (api, open) => api.removeRemoteChangeConnection(open.id, id),
      `Removed ${id}.`,
    );
    if (done) {
      const current = project();
      if (current) {
        const tests = Object.fromEntries(Object.entries(view(current.id).tests ?? {}).filter(([key]) => key !== id));
        patch(current.id, { tests });
      }
    }
    return done !== undefined;
  }

  const unbind = (key: RemoteChangeBindingKey) => {
    const current = project();
    return act(
      remoteChangeBindingBusyKey(key),
      (api, open) => api.unbindRemoteChange(open.id, key),
      `${remoteChangeSourceName(current && view(current.id).list, key.source)} no longer listens on ${key.channel}.`,
    );
  };

  function open(kind: RemoteChangeDialogKind, connection?: string): void {
    const current = project();
    if (!current) return;
    const list = view(current.id).list;
    const replacing = list?.connections.find((entry) => entry.id === connection)?.credential === 'stored';
    dialog.value = {
      projectId: current.id,
      kind,
      session: ++session,
      draft: emptyRemoteChangeDraft(list),
      ...(connection ? { connection } : {}),
      ...(kind === 'credential' ? { replacing } : {}),
    };
  }

  /** Keep the typed fields while Service or Source swaps the dialog's fields (no write). */
  function changeDraft(form: FormData): void {
    const current = dialog.value;
    if (!current || current.busy) return;
    dialog.value = {
      ...current,
      draft: remoteChangeDraftFromForm(form, current.draft, view(current.projectId).list),
      error: undefined,
    };
  }

  function cancel(): void {
    if (!dialog.value?.busy) dialog.value = undefined;
  }

  /** The credential, read once from the submitted form; never kept. */
  function credentialOf(form: FormData): string {
    const value = form.get(REMOTE_CHANGE_CREDENTIAL_FIELD);
    return typeof value === 'string' ? value.replace(/[\r\n]+$/, '') : '';
  }

  async function write(state: RemoteChangeDialogState, api: RemoteChangeTransport, form: FormData): Promise<string> {
    const { draft } = state,
      list = view(state.projectId).list;
    if (state.kind === 'add') {
      const credential = credentialOf(form);
      const answer = await api.putRemoteChangeConnection(
        state.projectId,
        draft.id,
        remoteChangeConnectionWrite(draft, list),
      );
      // The connection exists either way; a refused credential is reported, and Store Credential… retries it.
      if (credential) await api.putRemoteChangeCredential(state.projectId, draft.id, credential);
      if (answer.change === 'unchanged' && !credential) return `${draft.id} is unchanged.`;
      return credential ? `Saved ${draft.id} and its credential.` : `Saved ${draft.id}.`;
    }
    if (state.kind === 'credential') {
      const credential = credentialOf(form),
        connection = state.connection ?? '';
      if (!credential) throw new Error('Paste the credential.');
      const answer = await api.putRemoteChangeCredential(state.projectId, connection, credential);
      return answer.change === 'unchanged'
        ? `The credential for ${connection} is unchanged.`
        : `Stored the credential for ${connection}.`;
    }
    const answer = await api.bindRemoteChange(state.projectId, remoteChangeBindingWrite(draft));
    return answer.change === 'unchanged'
      ? 'That binding is unchanged.'
      : `${remoteChangeSourceName(view(state.projectId).list, draft.source)} now listens on ${draft.channel}.`;
  }

  async function submit(form: FormData): Promise<void> {
    const state = dialog.value,
      current = project();
    if (!state || state.busy || current?.id !== state.projectId) return;
    const list = view(current.id).list,
      draft = remoteChangeDraftFromForm(form, state.draft, list),
      problem = remoteChangeDraftProblem(state.kind, draft, list);
    if (problem) {
      dialog.value = { ...state, draft, error: problem };
      return;
    }
    const opened = { ...state, draft };
    dialog.value = { ...opened, busy: true, error: undefined };
    try {
      const notice = await write(opened, transport(current), form);
      if (dialog.peek()?.session === state.session) dialog.value = undefined;
      notify?.(notice);
    } catch (reason) {
      if (dialog.peek()?.session === state.session) dialog.value = { ...opened, busy: false, error: errorText(reason) };
      // An Add Connection whose credential write failed still created the connection.
      await refresh(current);
      return;
    }
    await refresh(current);
  }

  function retry(): Promise<void> {
    return refresh();
  }

  function reset(): void {
    views.value = {};
    dialog.value = undefined;
    latestRead.clear();
  }

  return {
    views,
    dialog,
    view,
    refresh,
    followHealth,
    test,
    remove,
    unbind,
    open,
    changeDraft,
    cancel,
    submit,
    retry,
    reset,
  };
}

export type RemoteChangeSettingsController = ReturnType<typeof createRemoteChangeSettings>;
