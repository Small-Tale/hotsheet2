import { signal } from 'kerfjs';

import type { SettingProvenance, SettingScope } from '../api';
import type { ConfirmationOptions } from '../confirmation';
import {
  AUTO_CONTEXT_KEY,
  findTicketGuidanceRow,
  planTicketGuidanceRemove,
  planTicketGuidanceSave,
  type TicketGuidanceCategory,
  ticketGuidanceDefaultScope,
  type TicketGuidanceKind,
  ticketGuidanceResetLabel,
  type TicketGuidanceRow,
  ticketGuidanceRows,
  ticketGuidanceTagProblem,
  ticketGuidanceTurnOffScope,
  type TicketGuidanceWrite,
  ticketGuidanceWritesShared,
} from '../ticket-guidance';

/** The registry routes the page reads and writes (HS2-Y3D3SW), as `Api` provides them. */
export interface TicketGuidanceClient {
  settingsProvenance(checkoutId: string, keys?: readonly string[]): Promise<SettingProvenance[]>;
  saveSettingScope(checkoutId: string, key: string, scope: SettingScope, value: unknown): Promise<SettingProvenance>;
  resetSettingScope(checkoutId: string, key: string, scope: SettingScope): Promise<SettingProvenance>;
}

/** One project's page state. */
export interface TicketGuidanceView {
  /** Undefined until the first read answers. */
  provenance?: SettingProvenance;
  /** A failed read's or write's message, shown with the last list. */
  error?: string;
  failed?: 'read' | 'write';
  /** A write from a row's menu is running. */
  saving?: boolean;
}

/** The dialog's fields as typed. */
export interface TicketGuidanceDraft {
  /** The tag being added (Add Tag Guidance only). */
  tag: string;
  text: string;
  scope: SettingScope;
}

/** The open Edit Guidance or Add Tag Guidance dialog. */
export interface TicketGuidanceDialogState {
  projectId: string;
  /** Increments per open, so its fields never show a previous session's values. */
  session: number;
  kind: TicketGuidanceKind;
  /** The entry being edited; absent while adding tag guidance. */
  key?: string;
  /** The category's name or the tag, for the title and hints. */
  label?: string;
  draft: TicketGuidanceDraft;
  /** The scopes Save To offers, widest first. */
  scopes: readonly SettingScope[];
  /** The built-in guidance this entry replaces. */
  builtIn?: string;
  /** Reset to … in the dialog: the next wider supplier's name, when the entry has a layer of its own. */
  resetTo?: string;
  busy?: boolean;
  /** Why the Tag cannot be added yet; Add Guidance stays disabled. */
  problem?: string;
  /** Why Save was refused, by the dialog's check or by the server. */
  error?: string;
}

export interface TicketGuidanceSettingsDependencies {
  /** The open project's client, or undefined when `projectId` is no longer open. */
  client: (projectId: string, quiet?: boolean) => TicketGuidanceClient | undefined;
  /** The categories the page lists (the project's categories). */
  categories: () => readonly TicketGuidanceCategory[];
  /** This machine's name for `Only on …` and `All projects on …`. */
  machine?: () => string | undefined;
  confirm: (options: ConfirmationOptions) => Promise<boolean>;
  /** A write landed in the committed shared settings (HS2-BDW1BN: toast after a shared write). */
  sharedWrite: () => void;
}

const failureMessage = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));
const SCOPES: readonly SettingScope[] = ['global', 'shared', 'local'];
const isScope = (value: unknown): value is SettingScope => SCOPES.includes(value as SettingScope);

/**
 * Project Settings › Ticket guidance (HS2-6HNKGA): the project's `auto_context` provenance, the row menu's
 * Turn Off, Reset and Delete, and the Edit/Add Guidance dialog. The dialog writes only on Save Guidance
 * (Design v1 choice A; HS2-RE1PS6), never while typing. Every action re-reads the setting first and plans its
 * per-scope writes from that fresh read, so another client's change to a different entry is kept.
 */
export function createTicketGuidanceSettings(dependencies: TicketGuidanceSettingsDependencies) {
  const { client, categories, machine = () => undefined, confirm, sharedWrite } = dependencies;
  const views = signal<Record<string, TicketGuidanceView>>({});
  const dialog = signal<TicketGuidanceDialogState | undefined>(undefined);
  const latestRead = new Map<string, number>();
  let session = 0;
  let queue: Promise<unknown> = Promise.resolve();

  const view = (projectId: string): TicketGuidanceView => views.value[projectId] ?? {};
  function store(projectId: string, next: TicketGuidanceView): void {
    views.value = { ...views.value, [projectId]: next };
  }
  const stillOpen = (opened: number) => dialog.value?.session === opened;
  const bumpRead = (projectId: string) => {
    const version = (latestRead.get(projectId) ?? 0) + 1;
    latestRead.set(projectId, version);
    return version;
  };

  async function readFresh(projectId: string, api: TicketGuidanceClient): Promise<SettingProvenance> {
    const provenance = (await api.settingsProvenance(projectId, [AUTO_CONTEXT_KEY])).at(0);
    if (!provenance) throw new Error('The server did not report the ticket guidance setting.');
    return provenance;
  }

  function refresh(projectId: string, quiet = false): Promise<void> {
    const api = client(projectId, quiet);
    if (!api) return Promise.resolve();
    const version = bumpRead(projectId);
    return readFresh(projectId, api)
      .then((provenance) => {
        // A read answering during this client's own write must not replace what the write stores.
        if (latestRead.get(projectId) !== version || view(projectId).saving) return;
        store(projectId, { provenance });
      })
      .catch((reason: unknown) => {
        if (latestRead.get(projectId) !== version) return;
        store(projectId, { ...view(projectId), error: failureMessage(reason), failed: 'read' });
      });
  }

  /** Apply per-scope writes in order with the page's other writes; resolves to the final provenance. */
  function apply(projectId: string, plan: (fresh: SettingProvenance) => TicketGuidanceWrite[]) {
    const run = queue.then(async () => {
      const api = client(projectId);
      if (!api) throw new Error('The project is no longer open.');
      bumpRead(projectId);
      store(projectId, { ...view(projectId), saving: true, error: undefined, failed: undefined });
      try {
        let next = await readFresh(projectId, api);
        const writes = plan(next);
        for (const write of writes)
          next =
            write.value === undefined
              ? await api.resetSettingScope(projectId, AUTO_CONTEXT_KEY, write.scope)
              : await api.saveSettingScope(projectId, AUTO_CONTEXT_KEY, write.scope, write.value);
        store(projectId, { provenance: next });
        if (ticketGuidanceWritesShared(writes)) sharedWrite();
        return next;
      } catch (reason) {
        store(projectId, { ...view(projectId), saving: false });
        throw reason;
      }
    });
    queue = run.catch(() => undefined);
    return run;
  }

  /** A row action's writes; a failure shows on the page with the last list. */
  async function rowAction(projectId: string, plan: (fresh: SettingProvenance) => TicketGuidanceWrite[]) {
    try {
      await apply(projectId, plan);
    } catch (reason) {
      store(projectId, { ...view(projectId), error: failureMessage(reason), failed: 'write' });
      void refresh(projectId, true);
    }
  }

  const rowIn = (provenance: SettingProvenance, kind: TicketGuidanceKind, key: string) =>
    findTicketGuidanceRow(provenance, categories(), kind, key);

  function turnOff(projectId: string, kind: TicketGuidanceKind, key: string): Promise<void> {
    return rowAction(projectId, (fresh) => {
      const row = rowIn(fresh, kind, key);
      return !row || row.off ? [] : planTicketGuidanceSave(fresh, kind, key, '', ticketGuidanceTurnOffScope(row));
    });
  }

  function reset(projectId: string, kind: TicketGuidanceKind, key: string): Promise<void> {
    return rowAction(projectId, (fresh) => planTicketGuidanceRemove(fresh, kind, key));
  }

  async function remove(projectId: string, key: string): Promise<void> {
    const confirmed = await confirm({
      title: `Delete “${key}” Tag Guidance?`,
      message: 'Tickets with this tag will no longer include this guidance for AI tools.',
      confirmLabel: 'Delete Guidance',
      tone: 'danger',
    });
    if (confirmed) await reset(projectId, 'tag', key);
  }

  function edit(projectId: string, kind: TicketGuidanceKind, key: string): void {
    const provenance = view(projectId).provenance,
      row = provenance && rowIn(provenance, kind, key);
    if (!provenance || !row) return;
    dialog.value = {
      projectId,
      session: ++session,
      kind,
      key,
      label: row.label,
      draft: { tag: key, text: row.text, scope: ticketGuidanceDefaultScope(provenance, row) },
      scopes: provenance.scopes,
      ...(row.builtIn === undefined ? {} : { builtIn: row.builtIn }),
      ...(row.source !== 'builtin' && row.overrides
        ? { resetTo: ticketGuidanceResetLabel(row.overrides, machine()) }
        : {}),
    };
  }

  function addTag(projectId: string): void {
    const provenance = view(projectId).provenance;
    if (!provenance) return;
    dialog.value = {
      projectId,
      session: ++session,
      kind: 'tag',
      draft: { tag: '', text: '', scope: ticketGuidanceDefaultScope(provenance) },
      scopes: provenance.scopes,
    };
  }

  function draftFrom(form: FormData, open: TicketGuidanceDialogState): TicketGuidanceDraft {
    const scope = form.get('ticket-guidance-scope'),
      text = form.get('ticket-guidance-text'),
      tag = form.get('ticket-guidance-tag');
    return {
      tag: open.key === undefined && typeof tag === 'string' ? tag : open.draft.tag,
      text: typeof text === 'string' ? text : open.draft.text,
      scope: isScope(scope) ? scope : open.draft.scope,
    };
  }

  function tagProblem(projectId: string, tag: string, provenance = view(projectId).provenance) {
    return provenance ? ticketGuidanceTagProblem(ticketGuidanceRows(provenance, []).tags, tag, machine()) : undefined;
  }

  /** Keep the typed fields and re-check the Tag as it changes (no write). */
  function changeDraft(form: FormData): void {
    const open = dialog.value;
    if (!open || open.busy) return;
    const draft = draftFrom(form, open),
      problem = open.key === undefined ? tagProblem(open.projectId, draft.tag) : undefined;
    dialog.value = { ...open, draft, problem, error: undefined };
  }

  function cancel(): void {
    if (!dialog.value?.busy) dialog.value = undefined;
  }

  async function submit(form: FormData): Promise<void> {
    const open = dialog.value;
    if (!open || open.busy) return;
    const draft = draftFrom(form, open),
      adding = open.key === undefined,
      key = adding ? draft.tag.trim() : open.key!;
    const refusal = adding
      ? !key
        ? 'Enter a tag.'
        : (tagProblem(open.projectId, key) ?? (!draft.text.trim() ? 'Enter the guidance for this tag.' : undefined))
      : undefined;
    if (refusal) {
      dialog.value = { ...open, draft, error: refusal };
      return;
    }
    dialog.value = { ...open, draft, busy: true, error: undefined, problem: undefined };
    try {
      await apply(open.projectId, (fresh) => {
        if (adding) {
          const problem = tagProblem(open.projectId, key, fresh);
          if (problem) throw new Error(problem);
        }
        const row = rowIn(fresh, open.kind, key);
        // Saving what already applies writes nothing (a built-in text, or an unchanged entry in place).
        if (
          row &&
          (row.source === 'builtin'
            ? draft.text === row.builtIn
            : row.source === draft.scope && row.text === draft.text)
        )
          return [];
        return planTicketGuidanceSave(fresh, open.kind, key, draft.text, draft.scope);
      });
      if (stillOpen(open.session)) dialog.value = undefined;
    } catch (reason) {
      if (stillOpen(open.session)) dialog.value = { ...open, draft, busy: false, error: failureMessage(reason) };
      void refresh(open.projectId, true);
    }
  }

  async function resetFromDialog(): Promise<void> {
    const open = dialog.value;
    if (!open?.key || open.busy) return;
    const key = open.key;
    dialog.value = { ...open, busy: true, error: undefined };
    try {
      await apply(open.projectId, (fresh) => planTicketGuidanceRemove(fresh, open.kind, key));
      if (stillOpen(open.session)) dialog.value = undefined;
    } catch (reason) {
      if (stillOpen(open.session)) dialog.value = { ...open, busy: false, error: failureMessage(reason) };
    }
  }

  /** The rows the page shows for a project, once its first read answers. */
  function rows(projectId: string): { categories: TicketGuidanceRow[]; tags: TicketGuidanceRow[] } | undefined {
    const provenance = view(projectId).provenance;
    return provenance ? ticketGuidanceRows(provenance, categories()) : undefined;
  }

  function clear(): void {
    views.value = {};
    dialog.value = undefined;
    latestRead.clear();
    queue = Promise.resolve();
  }

  return {
    views,
    dialog,
    view,
    rows,
    refresh,
    turnOff,
    reset,
    remove,
    edit,
    addTag,
    changeDraft,
    cancel,
    submit,
    resetFromDialog,
    clear,
  };
}

export type TicketGuidanceSettingsController = ReturnType<typeof createTicketGuidanceSettings>;
