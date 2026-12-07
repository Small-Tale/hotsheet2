import type { AutomationRule } from './api';

/**
 * Project Settings › Automation (HS2-Q60S9A, `docs/39-automation-rules.md`): pure helpers over a
 * project's ordered automation rules. The server validates the whole list again on every write.
 */

/** The built-in rule's id, reserved by the server; it is the `auto_group_new_tickets` setting. */
export const BUILT_IN_GROUP_RULE_ID = 'group-new-tickets';
export const MAX_AUTOMATION_RULES = 20;
export const MAX_AUTOMATION_RULE_NAME = 80;
export const MAX_AUTOMATION_INSTRUCTIONS = 4000;

export type AutomationRuleKind = AutomationRule['action']['kind'];
export type AutomationSessionMode = 'background' | 'terminal';

/** The Edit Automation Rule dialog's fields, kept while the dialog is open. */
export interface AutomationRuleDraft {
  name: string;
  when: string;
  kind: AutomationRuleKind;
  instructions: string;
  commandId: string;
  mode: AutomationSessionMode;
  /** Empty means the project's AI tools in order. */
  aiTool: string;
}

/** A command a session rule can start, by its saved id and title. */
export interface AutomationCommandChoice {
  id: string;
  title: string;
}

/**
 * The commands a session rule can start: only AI commands, which the server runs as an AI session
 * for the matched ticket (HS2-DFC0T3). Program and shell commands cannot work a ticket.
 */
export function automationCommandChoices(
  definitions: readonly { id: string; title: string; kind?: 'program' | 'shell' | 'ai' }[],
): AutomationCommandChoice[] {
  return definitions.filter((command) => command.kind === 'ai').map(({ id, title }) => ({ id, title }));
}

/**
 * Why a session rule cannot use New Terminal yet: the server cannot open a visible AI terminal for a
 * ticket on its own (HS2-NEHY0F). The choice stays visible but disabled until it can.
 */
export const AUTOMATION_TERMINAL_UNAVAILABLE =
  'Hot Sheet cannot open a terminal for a rule yet, so sessions run in the background.';

/** A new rule's starting fields: triage, every new ticket, a background session when switched. */
export function emptyAutomationDraft(): AutomationRuleDraft {
  return { name: '', when: '', kind: 'triage', instructions: '', commandId: '', mode: 'background', aiTool: '' };
}

export function automationDraftFromRule(rule: AutomationRule): AutomationRuleDraft {
  const draft = { ...emptyAutomationDraft(), name: rule.name, when: rule.when, aiTool: rule.ai_tool ?? '' };
  return rule.action.kind === 'triage'
    ? { ...draft, kind: 'triage', instructions: rule.action.instructions }
    : { ...draft, kind: 'session', commandId: rule.action.command_id, mode: rule.action.mode };
}

/** Read the dialog's form into a draft; a field the form does not show keeps `previous`'s value. */
export function automationDraftFromForm(form: FormData, previous: AutomationRuleDraft): AutomationRuleDraft {
  const text = (name: string, fallback: string) => {
    const value = form.get(name);
    return typeof value === 'string' ? value : fallback;
  };
  const kind = text('automation-then', previous.kind),
    mode = text('automation-session', previous.mode);
  return {
    name: text('automation-name', previous.name),
    when: text('automation-when', previous.when),
    kind: kind === 'session' ? 'session' : 'triage',
    instructions: text('automation-instructions', previous.instructions),
    commandId: text('automation-command', previous.commandId),
    mode: mode === 'terminal' ? 'terminal' : 'background',
    aiTool: text('automation-ai-tool', previous.aiTool),
  };
}

/** Unicode scalar values, as the server counts a name's or instructions' characters. */
function characters(text: string): number {
  return Array.from(text).length;
}

/** Why a draft cannot be saved yet, in the dialog's words; undefined when it can. */
export function automationDraftProblem(draft: AutomationRuleDraft): string | undefined {
  const name = draft.name.trim();
  if (!name) return 'Name the rule.';
  if (characters(name) > MAX_AUTOMATION_RULE_NAME)
    return `Use a name of at most ${String(MAX_AUTOMATION_RULE_NAME)} characters.`;
  if (/[\r\n]/.test(draft.when)) return 'Use a one-line search.';
  if (draft.kind === 'triage') {
    if (!draft.instructions.trim()) return 'Write the instructions for the AI.';
    if (characters(draft.instructions) > MAX_AUTOMATION_INSTRUCTIONS)
      return `Use instructions of at most ${String(MAX_AUTOMATION_INSTRUCTIONS)} characters.`;
  } else if (!draft.commandId.trim()) return 'Choose the command the session starts.';
  return undefined;
}

/** The stored rule for a draft; `id` and `enabled` come from the rule being edited, or a new id. */
export function automationRuleFromDraft(draft: AutomationRuleDraft, id: string, enabled = true): AutomationRule {
  const tool = draft.aiTool.trim();
  return {
    id,
    name: draft.name.trim(),
    enabled,
    when: draft.when.trim(),
    action:
      draft.kind === 'triage'
        ? { kind: 'triage', instructions: draft.instructions.trim() }
        : { kind: 'session', command_id: draft.commandId, mode: draft.mode },
    ...(tool ? { ai_tool: tool } : {}),
  };
}

/**
 * A new rule id from its name plus a short random suffix: lowercase letters, digits and `-`,
 * at most 64 characters, unique among `taken`, and never the built-in rule's id.
 */
export function automationRuleId(name: string, taken: readonly string[], random: () => number = Math.random): string {
  const base =
    name
      .toLowerCase()
      .normalize('NFKD')
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 48)
      .replace(/-+$/g, '') || 'rule';
  for (;;) {
    const suffix = Math.floor(random() * 36 ** 4)
      .toString(36)
      .padStart(4, '0');
    const id = `${base}-${suffix}`;
    if (id !== BUILT_IN_GROUP_RULE_ID && !taken.includes(id)) return id;
  }
}

/** The row hint: "When <search> · Then <action>", naming the command a session rule starts. */
export function automationRuleHint(rule: AutomationRule, commands: readonly AutomationCommandChoice[]): string {
  const when = rule.when.trim() ? `When ${rule.when.trim()}` : 'When any ticket is created';
  if (rule.action.kind === 'triage') return `${when} · Then triage with AI`;
  const { command_id: commandId, mode } = rule.action,
    command = commands.find((entry) => entry.id === commandId)?.title ?? 'a missing command';
  return `${when} · Then start “${command}” ${mode === 'terminal' ? 'in a new terminal' : 'in the background'}`;
}

/** Move one rule up (`-1`) or down (`1`); out-of-range moves return the list unchanged. */
export function moveAutomationRule(rules: readonly AutomationRule[], id: string, delta: -1 | 1): AutomationRule[] {
  const from = rules.findIndex((rule) => rule.id === id),
    to = from + delta;
  if (from < 0 || to < 0 || to >= rules.length) return [...rules];
  const next = [...rules];
  const [moved] = next.splice(from, 1);
  next.splice(to, 0, moved);
  return next;
}

/** Replace the rule with `rule.id`, or append it when it is new. */
export function upsertAutomationRule(rules: readonly AutomationRule[], rule: AutomationRule): AutomationRule[] {
  return rules.some((entry) => entry.id === rule.id)
    ? rules.map((entry) => (entry.id === rule.id ? rule : entry))
    : [...rules, rule];
}
