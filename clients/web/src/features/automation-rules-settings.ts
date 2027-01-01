import { signal } from 'kerfjs';

import type { AutomationRule } from '../api';
import {
  automationDraftFromForm,
  automationDraftFromRule,
  automationDraftProblem,
  type AutomationRuleDraft,
  type AutomationRuleDropTarget,
  automationRuleFromDraft,
  automationRuleId,
  emptyAutomationDraft,
  MAX_AUTOMATION_RULES,
  reorderAutomationRules,
  upsertAutomationRule,
} from '../automation-rules';
import type { ConfirmationOptions } from '../confirmation';
import { errorText } from '../json-value';

/** One project's rule list as Settings › Automation shows it. */
export interface AutomationRulesView {
  /** Undefined until the first read answers. */
  rules?: readonly AutomationRule[];
  /** A failed read's or list write's message, shown with the last list. */
  error?: string;
  /** Whether the failure was a read (Retry reads again) or a write. */
  failed?: 'read' | 'write';
  /** A list write (Turn On / Turn Off, move, delete) is running. */
  saving?: boolean;
}

/** The open Edit Automation Rule (or New Automation Rule) dialog. */
export interface AutomationRuleDialogState {
  projectId: string;
  /** Increments per open, so its fields never show a previous session's values. */
  session: number;
  /** The rule being edited; absent for a new rule. */
  ruleId?: string;
  draft: AutomationRuleDraft;
  busy?: boolean;
  /** Why Save Changes was refused, by the dialog's check or by the server. */
  error?: string;
}

type ControllerProject = { id: string };

export interface AutomationRulesSettingsDependencies<P extends ControllerProject> {
  project: () => P | undefined;
  read: (project: P) => Promise<readonly AutomationRule[]>;
  write: (project: P, rules: readonly AutomationRule[]) => Promise<readonly AutomationRule[]>;
  confirm: (options: ConfirmationOptions) => Promise<boolean>;
  /** Defaults to `Math.random`; tests pin new ids. */
  random?: () => number;
}

/**
 * Project Settings › Automation (HS2-Q60S9A): the project's ordered automation rules and the Edit
 * Automation Rule dialog. Every change writes the whole list (`PUT /automation-rules`); Turn On / Turn Off,
 * a drag or keyboard reorder and Delete write at once, and the dialog writes only on Save Changes, never while
 * typing (HS2-RE1PS6). Each read keeps only the newest answer for a project.
 */
/** HS2-QRQ3JJ: why Save Changes refuses an edit of a rule that was deleted elsewhere. */
export const AUTOMATION_RULE_DELETED =
  'This rule was deleted elsewhere, so the edit was not saved. Cancel to close, or create it again with New Rule.';

export function createAutomationRulesSettings<P extends ControllerProject>(
  dependencies: AutomationRulesSettingsDependencies<P>,
) {
  const { project, read, write, confirm, random = Math.random } = dependencies;
  const views = signal<Record<string, AutomationRulesView>>({});
  const dialog = signal<AutomationRuleDialogState | undefined>(undefined);
  const latestRead = new Map<string, number>();
  let session = 0;
  let writes = Promise.resolve();

  /** Whether the dialog session that started an await is still the open one. */
  const stillOpen = (opened: number) => dialog.value?.session === opened;
  const view = (projectId: string): AutomationRulesView => views.value[projectId] ?? {};
  function store(projectId: string, next: AutomationRulesView): void {
    views.value = { ...views.value, [projectId]: next };
  }
  const listed = (projectId: string) => view(projectId).rules ?? [];

  function refresh(current = project()): Promise<void> {
    if (!current) return Promise.resolve();
    const version = (latestRead.get(current.id) ?? 0) + 1;
    latestRead.set(current.id, version);
    return read(current)
      .then((rules) => {
        if (latestRead.get(current.id) !== version) return;
        // A change announced during this client's own write must not replace the list being written
        // (HS2-PV2F9H); the write stores the server's answer when it finishes.
        if (view(current.id).saving) return;
        store(current.id, { rules });
      })
      .catch((reason: unknown) => {
        if (latestRead.get(current.id) !== version) return;
        store(current.id, { ...view(current.id), error: errorText(reason), failed: 'read' });
      });
  }

  /** Write a whole list in order with the others; resolves to the server's error, if any. */
  function save(current: P, next: (rules: readonly AutomationRule[]) => AutomationRule[]): Promise<string | undefined> {
    const run = writes.then(async () => {
      const before = listed(current.id),
        rules = next(before);
      // A read answering during the write must not replace the list being written.
      latestRead.set(current.id, (latestRead.get(current.id) ?? 0) + 1);
      store(current.id, { rules, saving: true });
      try {
        const saved = await write(current, rules);
        store(current.id, { rules: saved });
        return undefined;
      } catch (reason) {
        const message = errorText(reason);
        store(current.id, { rules: before, error: message, failed: 'write' });
        return message;
      }
    });
    writes = run.then(() => undefined);
    return run;
  }

  /**
   * Turn On / Turn Off from the rule's selection menu (HS2-549969): one list write for every rule named,
   * after the writes before it. Rules no longer listed are skipped.
   */
  function setEnabled(ids: readonly string[], enabled: boolean): Promise<void> {
    const current = project(),
      named = new Set(ids);
    if (!current || !listed(current.id).some((rule) => named.has(rule.id))) return Promise.resolve();
    return save(current, (rules) => rules.map((rule) => (named.has(rule.id) ? { ...rule, enabled } : rule))).then(
      () => undefined,
    );
  }

  /** A drag or Alt+Shift+Arrow reorder (HS2-6ZC49J); a move that changes nothing writes nothing. */
  function reorder(sourceIds: readonly string[], target: AutomationRuleDropTarget): Promise<void> {
    const current = project();
    if (!current) return Promise.resolve();
    const rules = listed(current.id),
      next = reorderAutomationRules(rules, sourceIds, target);
    if (next.every((rule, index) => rule.id === rules[index]?.id)) return Promise.resolve();
    return save(current, (latest) => reorderAutomationRules(latest, sourceIds, target)).then(() => undefined);
  }

  async function remove(id: string): Promise<boolean> {
    const current = project(),
      rule = current && listed(current.id).find((entry) => entry.id === id);
    if (!current || !rule) return false;
    const confirmed = await confirm({
      title: `Delete “${rule.name}”?`,
      message: 'New tickets will no longer run this rule. Tickets it already changed keep their changes.',
      confirmLabel: 'Delete Rule',
      tone: 'danger',
    });
    if (!confirmed) return false;
    const error = await save(current, (rules) => rules.filter((entry) => entry.id !== id));
    return error === undefined;
  }

  /** New Rule…, or Customize… with a built-in rule's fields (HS2-FK6PBA); nothing is written until Save. */
  function openNew(draft: AutomationRuleDraft = emptyAutomationDraft()): void {
    const current = project();
    if (!current) return;
    dialog.value = {
      projectId: current.id,
      session: ++session,
      draft,
      ...(listed(current.id).length >= MAX_AUTOMATION_RULES
        ? { error: `A project can have at most ${String(MAX_AUTOMATION_RULES)} automation rules.` }
        : {}),
    };
  }

  function edit(id: string): void {
    const current = project(),
      rule = current && listed(current.id).find((entry) => entry.id === id);
    if (!current || !rule) return;
    dialog.value = { projectId: current.id, session: ++session, ruleId: id, draft: automationDraftFromRule(rule) };
  }

  /** Keep the typed fields while Then swaps the action's fields (no write). */
  function changeDraft(form: FormData): void {
    const open = dialog.value;
    if (!open || open.busy) return;
    dialog.value = { ...open, draft: automationDraftFromForm(form, open.draft), error: undefined };
  }

  function cancel(): void {
    if (!dialog.value?.busy) dialog.value = undefined;
  }

  async function submit(form: FormData): Promise<void> {
    const open = dialog.value,
      current = project();
    if (!open || open.busy || current?.id !== open.projectId) return;
    const draft = automationDraftFromForm(form, open.draft),
      problem = automationDraftProblem(draft);
    if (problem) {
      dialog.value = { ...open, draft, error: problem };
      return;
    }
    const existing = open.ruleId ? listed(current.id).find((rule) => rule.id === open.ruleId) : undefined;
    // HS2-QRQ3JJ: the rule this dialog edits was deleted elsewhere (another client, the CLI or a
    // pull) and a reread dropped it. Saving would add it back under a new id and enabled, so the
    // dialog refuses and keeps the fields instead.
    if (open.ruleId && !existing) {
      dialog.value = { ...open, draft, error: AUTOMATION_RULE_DELETED };
      return;
    }
    const id =
      existing?.id ??
      automationRuleId(
        draft.name,
        listed(current.id).map((rule) => rule.id),
        random,
      );
    const rule = automationRuleFromDraft(draft, id, existing?.enabled ?? true);
    dialog.value = { ...open, draft, busy: true, error: undefined };
    // An edit only ever replaces its rule: one deleted while this write waited is not re-added.
    const error = await save(current, (rules) =>
      existing ? rules.map((entry) => (entry.id === rule.id ? rule : entry)) : upsertAutomationRule(rules, rule),
    );
    if (!stillOpen(open.session)) return;
    if (error === undefined) {
      dialog.value = undefined;
    } else {
      // The list keeps its last saved state; the refusal shows in the dialog, not the page.
      store(current.id, { rules: listed(current.id) });
      dialog.value = { ...open, draft, busy: false, error };
    }
  }

  async function removeFromDialog(): Promise<void> {
    const open = dialog.value;
    if (!open?.ruleId || open.busy) return;
    if (await remove(open.ruleId)) {
      if (stillOpen(open.session)) dialog.value = undefined;
    }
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
    setEnabled,
    reorder,
    remove,
    openNew,
    edit,
    changeDraft,
    cancel,
    submit,
    removeFromDialog,
    retry,
    reset,
  };
}

export type AutomationRulesSettingsController = ReturnType<typeof createAutomationRulesSettings>;
