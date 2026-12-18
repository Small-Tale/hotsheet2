import { signal } from 'kerfjs';

import {
  type ClaimBackendDialogKind,
  type ClaimBackendDraft,
  claimBackendDraftFromForm,
  claimBackendDraftProblem,
  claimBackendWriteFromDraft,
  claimSourceTarget,
  emptyClaimBackendDraft,
} from '../claim-backends-model';
import type {
  ClaimBackendChange,
  ClaimBackendList,
  ClaimBackendScopeName,
  ClaimBackendTestReport,
  ClaimBackendWrite,
  ClaimBackendWriteResult,
} from '../claim-backends-response-schema';
import type { ConfirmationOptions } from '../confirmation';
import { errorText } from '../json-value';

/** The server calls Settings › Claim backends makes for one project (`Api`'s claim backend methods). */
export interface ClaimBackendTransport {
  claimBackends(checkoutId: string): Promise<ClaimBackendList>;
  putClaimBackend(
    checkoutId: string,
    scope: ClaimBackendScopeName,
    id: string,
    write: ClaimBackendWrite,
  ): Promise<ClaimBackendWriteResult>;
  removeClaimBackend(checkoutId: string, scope: ClaimBackendScopeName, id: string): Promise<ClaimBackendChange>;
  testClaimBackend(checkoutId: string, id: string): Promise<ClaimBackendTestReport>;
  claimBackendKey(checkoutId: string, id: string, key?: string): Promise<ClaimBackendChange>;
  bindClaimNamespace(
    checkoutId: string,
    scope: ClaimBackendScopeName,
    namespace: string,
    configuration: string,
  ): Promise<ClaimBackendChange>;
  unbindClaimNamespace(
    checkoutId: string,
    scope: ClaimBackendScopeName,
    namespace: string,
  ): Promise<ClaimBackendChange>;
  bindClaimSource(
    checkoutId: string,
    scope: ClaimBackendScopeName,
    source: string,
    target: { configuration: string } | { like: string },
  ): Promise<ClaimBackendChange>;
  unbindClaimSource(checkoutId: string, scope: ClaimBackendScopeName, source: string): Promise<ClaimBackendChange>;
}

/** One project's Claim backends page. */
export interface ClaimBackendSettingsView {
  /** Undefined until the first read answers. */
  list?: ClaimBackendList;
  /** A failed read's or row action's message, shown with the last list. */
  error?: string;
  failed?: 'read' | 'write';
  /** Configurations, namespaces or sources with an action running, as `kind:scope:name`. */
  busy?: readonly string[];
  /** The latest test answer per configuration id. */
  tests?: Readonly<Partial<Record<string, ClaimBackendTestReport>>>;
  /** What the last add left to do (key import, the Upstash token), from the server. */
  nextSteps?: readonly string[];
}

/** The open dialog. */
export interface ClaimBackendDialogState {
  projectId: string;
  kind: ClaimBackendDialogKind;
  /** Increments per open, so fields never show a previous session's values. */
  session: number;
  draft: ClaimBackendDraft;
  /** The configuration a key import targets. */
  configuration?: string;
  busy?: boolean;
  error?: string;
}

type ControllerProject = { id: string };

export interface ClaimBackendSettingsDependencies<P extends ControllerProject> {
  project: () => P | undefined;
  transport: (project: P) => ClaimBackendTransport;
  confirm: (options: ConfirmationOptions) => Promise<boolean>;
  notify?: (message: string) => void;
}

/** A row action's busy key. */
export const claimBusyKey = (kind: 'backend' | 'namespace' | 'source', scope: ClaimBackendScopeName, name: string) =>
  `${kind}:${scope}:${name}`;

/**
 * Project Settings › Claim backends (HS2-VXGJTD): the project's and this machine's claim backend
 * configurations and bindings through `/checkouts/{id}/resource-claim-backends`, the same workflow
 * as `hotsheet-cli resource backend|namespace|source`. Reads keep only the newest answer per project;
 * each write rereads the list. Dialogs write only on submit, never while typing (HS2-RE1PS6).
 */
export function createClaimBackendSettings<P extends ControllerProject>(
  dependencies: ClaimBackendSettingsDependencies<P>,
) {
  const { project, transport, confirm, notify } = dependencies;
  const views = signal<Record<string, ClaimBackendSettingsView>>({});
  const dialog = signal<ClaimBackendDialogState | undefined>(undefined);
  const latestRead = new Map<string, number>();
  let session = 0;

  const view = (projectId: string): ClaimBackendSettingsView => views.value[projectId] ?? {};
  function patch(projectId: string, next: Partial<ClaimBackendSettingsView>): void {
    views.value = { ...views.value, [projectId]: { ...view(projectId), ...next } };
  }

  function refresh(current = project()): Promise<void> {
    if (!current) return Promise.resolve();
    const version = (latestRead.get(current.id) ?? 0) + 1;
    latestRead.set(current.id, version);
    return transport(current)
      .claimBackends(current.id)
      .then((list) => {
        if (latestRead.get(current.id) !== version) return;
        const { failed } = view(current.id);
        patch(current.id, { list, ...(failed === 'read' ? { error: undefined, failed: undefined } : {}) });
      })
      .catch((reason: unknown) => {
        if (latestRead.get(current.id) !== version) return;
        patch(current.id, { error: errorText(reason), failed: 'read' });
      });
  }

  /** Run one row action, then reread; a refusal stays on the page and in a toast. */
  async function act<T>(key: string, run: (api: ClaimBackendTransport, current: P) => Promise<T>, done: string) {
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
      claimBusyKey('backend', 'project', id),
      (api, open) => api.testClaimBackend(open.id, id),
      `Tested ${id}.`,
    );
    if (report) patch(current.id, { tests: { ...view(current.id).tests, [id]: report } });
  }

  const generateKey = (id: string) =>
    act(
      claimBusyKey('backend', 'project', id),
      (api, open) => api.claimBackendKey(open.id, id),
      `Key ready for ${id}.`,
    );

  async function remove(scope: ClaimBackendScopeName, id: string): Promise<boolean> {
    const confirmed = await confirm({
      title: `Remove “${id}”?`,
      message:
        scope === 'project'
          ? 'Everyone with this project stops seeing this backend. Its key stays in each machine’s credential store.'
          : 'Every project on this machine stops seeing this backend. Its key stays in the credential store.',
      confirmLabel: 'Remove Backend',
      tone: 'danger',
    });
    if (!confirmed) return false;
    const done = await act(
      claimBusyKey('backend', scope, id),
      (api, open) => api.removeClaimBackend(open.id, scope, id),
      `Removed ${id}.`,
    );
    return done !== undefined;
  }

  const unbindNamespace = (scope: ClaimBackendScopeName, namespace: string) =>
    act(
      claimBusyKey('namespace', scope, namespace),
      (api, open) => api.unbindClaimNamespace(open.id, scope, namespace),
      `Namespace ${namespace} uses this machine’s local backend again.`,
    );

  const unbindSource = (scope: ClaimBackendScopeName, source: string) =>
    act(
      claimBusyKey('source', scope, source),
      (api, open) => api.unbindClaimSource(open.id, scope, source),
      `Ticket claims of ${source} no longer use a claim backend.`,
    );

  function open(kind: ClaimBackendDialogKind, configuration?: string): void {
    const current = project();
    if (!current) return;
    dialog.value = {
      projectId: current.id,
      kind,
      session: ++session,
      draft: emptyClaimBackendDraft(),
      ...(configuration ? { configuration } : {}),
    };
  }

  /** Keep the typed fields while Kind or Scope swaps the dialog's fields (no write). */
  function changeDraft(form: FormData): void {
    const current = dialog.value;
    if (!current || current.busy) return;
    dialog.value = { ...current, draft: claimBackendDraftFromForm(form, current.draft), error: undefined };
  }

  function cancel(): void {
    if (!dialog.value?.busy) dialog.value = undefined;
  }

  async function write(
    state: ClaimBackendDialogState,
    api: ClaimBackendTransport,
    form: FormData,
  ): Promise<{ notice: string; nextSteps?: readonly string[] }> {
    const { draft } = state;
    if (state.kind === 'add') {
      const answer = await api.putClaimBackend(
        state.projectId,
        draft.scope,
        draft.id,
        claimBackendWriteFromDraft(draft),
      );
      return {
        notice: answer.change === 'unchanged' ? `${draft.id} is unchanged.` : `Saved ${draft.id}.`,
        nextSteps: answer.next_steps,
      };
    }
    if (state.kind === 'bind-namespace') {
      await api.bindClaimNamespace(
        state.projectId,
        draft.scope,
        draft.namespace,
        draft.target.replace(/^backend:/, ''),
      );
      return { notice: `Namespace ${draft.namespace} now uses ${draft.target.replace(/^backend:/, '')}.` };
    }
    if (state.kind === 'bind-source') {
      const target = claimSourceTarget(draft.target);
      if (!target) throw new Error('Choose a backend or a source to match.');
      const answer = await api.bindClaimSource(state.projectId, draft.scope, draft.source, target);
      return { notice: `Ticket claims of ${draft.source} now use ${answer.configuration ?? 'the backend'}.` };
    }
    // Import Key: the key is read from the form once and never kept in the draft or a signal.
    const key = form.get('claim-backend-key-value');
    if (typeof key !== 'string' || !key.trim()) throw new Error('Paste the key exported on the other machine.');
    await api.claimBackendKey(state.projectId, state.configuration ?? '', key.trim());
    return { notice: `Key imported for ${state.configuration ?? 'the backend'}.` };
  }

  async function submit(form: FormData): Promise<void> {
    const state = dialog.value,
      current = project();
    if (!state || state.busy || current?.id !== state.projectId) return;
    const draft = claimBackendDraftFromForm(form, state.draft),
      problem = claimBackendDraftProblem(state.kind, draft);
    if (problem) {
      dialog.value = { ...state, draft, error: problem };
      return;
    }
    const opened = { ...state, draft };
    dialog.value = { ...opened, busy: true, error: undefined };
    try {
      const { notice, nextSteps } = await write(opened, transport(current), form);
      if (dialog.peek()?.session === state.session) dialog.value = undefined;
      patch(current.id, { nextSteps: nextSteps ?? [] });
      notify?.(notice);
    } catch (reason) {
      if (dialog.peek()?.session === state.session) dialog.value = { ...opened, busy: false, error: errorText(reason) };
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
    test,
    generateKey,
    remove,
    unbindNamespace,
    unbindSource,
    open,
    changeDraft,
    cancel,
    submit,
    retry,
    reset,
  };
}

export type ClaimBackendSettingsController = ReturnType<typeof createClaimBackendSettings>;
