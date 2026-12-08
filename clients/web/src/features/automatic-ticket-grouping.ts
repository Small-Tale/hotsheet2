import type { Signal } from 'kerfjs';

import type { AiToolDefaults, Api, TicketRow as WireTicketRow, TurnStreamEnvelope } from '../api';
import {
  AUTOMATIC_GROUP_TICKET_LIMIT,
  type AutomaticGroupAssignment,
  AutomaticGroupReplyError,
  type AutomaticGroupTicket,
  buildAutomaticGroupPrompt,
  parseAutomaticGroupAssignments,
} from '../automatic-ticket-group';
import type { Project } from '../interactions/types';
import { ticketGroupNameKey, type TicketGroupOption } from '../ticket-groups';

/** Connection ids of private Automatic turns start with this, so they never join a conversation. */
export const AUTOMATIC_GROUP_CONNECTION_PREFIX = 'hotsheet-automatic-group-';
/** How long the AI may take before the turn is interrupted and nothing changes. */
export const AUTOMATIC_GROUP_TIMEOUT_MS = 180_000;

type DriveClient = Pick<Api, 'createToolConnection' | 'sendToolTurn' | 'interruptToolTurn' | 'deleteToolConnection'>;

export interface AutomaticTicketGroupingDependencies {
  project: () => Project | undefined;
  /** The drive client for the open project. */
  driveClient: (project: Project) => DriveClient;
  /**
   * The project's available AI tool selections in configured order: the default tool (`ai.defaults`)
   * first, then its Backup AI Providers (HS2-G86TV3). Empty when no configured tool is available.
   */
  selections: () => readonly AiToolDefaults[];
  toolLabel: (tool: string) => string;
  groups: () => readonly TicketGroupOption[];
  /** The rows that selection keys (source-qualified ids, HS2-0SB96H) name. */
  rowsFor: (keys: readonly string[]) => WireTicketRow[];
  /** Why the tickets cannot be grouped, such as a provider without group support. */
  disabledReason: (keys: readonly string[]) => string | undefined;
  /** Move tickets, by selection key, into an existing group: an ordinary, undoable bulk update. */
  assignExisting: (keys: string[], group: string) => Promise<boolean>;
  /** Create a group by name, then move the tickets, by selection key, into it. */
  assignNew: (name: string, keys: string[]) => Promise<{ id: string; name: string }>;
  showToast: (message: string) => void;
  /** The running request's busy label for the app's corner status; undefined when idle. */
  busy: Signal<string | undefined>;
  timeoutMs?: number;
  newId?: () => string;
}

interface PendingTurn {
  turnId: string;
  output: string;
  finish: (outcome: { reason: string; message?: string }) => void;
}

const failureMessage = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));

/** Why one tool's attempt at one chunk did not produce usable assignments. */
type AttemptFailure = { kind: 'turn' | 'reply'; label: string; message: string };
const plural = (count: number) => `${count} ticket${count === 1 ? '' : 's'}`;

/**
 * Add to Group › Automatic (HS2-4C32A0): ask the project's default AI tool, in a private one-shot
 * drive connection that opens nothing, to choose an existing group for the tickets or name a new
 * one. The app's corner status shows the request while it runs. The reply is validated and applied
 * through the ordinary group writes, so Undo reverses it. No tool, a failed or timed-out turn, and
 * an unusable reply each show a toast and change nothing. The connection is closed afterwards.
 */
export function createAutomaticTicketGrouping(dependencies: AutomaticTicketGroupingDependencies) {
  const {
    project,
    driveClient,
    selections,
    toolLabel,
    groups,
    rowsFor,
    disabledReason,
    assignExisting,
    assignNew,
    showToast,
    busy,
    timeoutMs = AUTOMATIC_GROUP_TIMEOUT_MS,
    newId = () => crypto.randomUUID(),
  } = dependencies;
  const pending = new Map<string, PendingTurn>();

  /**
   * Take a streamed turn event that belongs to a private Automatic connection. Returns whether it
   * did, so the caller keeps it out of every conversation.
   */
  function claimTurnEvent(envelope: TurnStreamEnvelope): boolean {
    if (!envelope.connection_id.startsWith(AUTOMATIC_GROUP_CONNECTION_PREFIX)) return false;
    const turn = pending.get(envelope.connection_id);
    if (!turn || (envelope.turn_id !== undefined && envelope.turn_id !== turn.turnId)) return true;
    const event = envelope.event;
    if (event.type === 'output' && typeof event.content === 'string') turn.output += event.content;
    if (event.type === 'done')
      turn.finish({
        reason: typeof event.reason === 'string' ? event.reason : 'failed',
        ...(typeof event.message === 'string' ? { message: event.message } : {}),
      });
    return true;
  }

  /** Send the turn and wait for its `done` event, or `limitMs`. Resolves the reply text. */
  async function ask(
    client: DriveClient,
    current: Project,
    chosen: AiToolDefaults,
    prompt: string,
    limitMs: number,
  ): Promise<string> {
    const connectionId = `${AUTOMATIC_GROUP_CONNECTION_PREFIX}${newId()}`,
      turnId = newId();
    let timer: ReturnType<typeof setTimeout> | undefined,
      created = false;
    const outcome = new Promise<{ reason: string; message?: string }>((resolve) => {
      pending.set(connectionId, { turnId, output: '', finish: resolve });
      timer = setTimeout(() => {
        resolve({ reason: 'timeout' });
      }, limitMs);
    });
    try {
      const connection = await client.createToolConnection({
        tool: chosen.tool,
        checkout: current.id,
        connection_id: connectionId,
        ...(chosen.model ? { model: chosen.model } : {}),
        ...(chosen.effort ? { effort: chosen.effort } : {}),
      });
      created = true;
      if (!connection.actions?.includes('send_turn'))
        throw new Error(`${toolLabel(chosen.tool)} cannot answer a one-shot request.`);
      await client.sendToolTurn(connection.id, prompt, connection.session_id, {}, turnId);
      const result = await outcome;
      if (result.reason === 'timeout') {
        await client.interruptToolTurn(connectionId).catch(() => undefined);
        throw new Error(`${toolLabel(chosen.tool)} did not answer in time.`);
      }
      if (result.reason !== 'completed')
        throw new Error(result.message ?? `${toolLabel(chosen.tool)} stopped before answering.`);
      return pending.get(connectionId)?.output ?? '';
    } finally {
      clearTimeout(timer);
      pending.delete(connectionId);
      if (created) await client.deleteToolConnection(current.id, connectionId).catch(() => undefined);
    }
  }

  /**
   * Ask each available tool in configured order until one returns usable assignments for the chunk
   * (HS2-G86TV3), like background grouping's Backup AI Providers (HS2-RWA8V6). A failed, timed-out
   * or unusable turn moves to the next tool; all attempts share one `timeoutMs` budget, so a slow
   * primary cannot extend the wait. Resolves the assignments, or every attempt's failure.
   */
  async function askInOrder(
    current: Project,
    candidates: readonly AiToolDefaults[],
    chunk: readonly AutomaticGroupTicket[],
    known: readonly TicketGroupOption[],
  ): Promise<AutomaticGroupAssignment[] | { failures: AttemptFailure[]; untried: string[] }> {
    const deadline = Date.now() + timeoutMs,
      prompt = buildAutomaticGroupPrompt(chunk, known),
      failures: AttemptFailure[] = [];
    for (const [index, chosen] of candidates.entries()) {
      const label = toolLabel(chosen.tool),
        remaining = deadline - Date.now();
      if (remaining <= 0) return { failures, untried: candidates.slice(index).map((item) => toolLabel(item.tool)) };
      busy.value = `Asking ${label} to choose groups…`;
      let reply: string;
      try {
        reply = await ask(driveClient(current), current, chosen, prompt, remaining);
      } catch (failure) {
        failures.push({ kind: 'turn', label, message: failureMessage(failure) });
        continue;
      }
      try {
        return parseAutomaticGroupAssignments(reply, chunk, known);
      } catch (failure) {
        const detail = failure instanceof AutomaticGroupReplyError ? failure.message : failureMessage(failure);
        failures.push({ kind: 'reply', label, message: detail });
      }
    }
    return { failures, untried: [] };
  }

  /** One toast for a chunk no tool could answer; a single attempt keeps its original wording. */
  function failureToast({ failures, untried }: { failures: AttemptFailure[]; untried: string[] }): string {
    const [only] = failures;
    if (failures.length === 1 && untried.length === 0)
      return only.kind === 'turn'
        ? `Automatic grouping failed: ${only.message} No group was changed.`
        : `Automatic grouping could not use ${only.label}’s answer: ${only.message} No group was changed.`;
    const tried = failures.map(({ kind, label, message }) =>
        kind === 'turn' ? `${label}: ${message}` : `${label}’s answer: ${message}`,
      ),
      skipped = untried.length > 0 ? ` No time was left to ask ${untried.join(', ')}.` : '';
    return `Automatic grouping failed with every AI tool. ${tried.join(' ')}${skipped} No group was changed.`;
  }

  /** Run Automatic for the tickets. Resolves whether a group was applied. */
  async function run(keys: readonly string[]): Promise<boolean> {
    const current = project(),
      targets = [...keys];
    if (!current || targets.length === 0 || busy.value !== undefined) return false;
    const reason = disabledReason(targets);
    if (reason) {
      showToast(reason);
      return false;
    }
    const candidates = selections();
    if (candidates.length === 0) {
      showToast('Automatic grouping needs an AI tool. Set one up in AI settings; no group was changed.');
      return false;
    }
    const targetRows = rowsFor(targets),
      known = groups(),
      rows = targetRows.map((row) => ({ slug: row.slug, title: row.title, category: row.category })),
      // The AI answers by slug; each answer applies only to the selected tickets carrying it (HS2-0SB96H).
      keysBySlug = new Map<string, string[]>();
    for (const row of targetRows) keysBySlug.set(row.slug, [...(keysBySlug.get(row.slug) ?? []), row.qualified_id]);
    const label = toolLabel(candidates[0].tool);
    busy.value = `Asking ${label} to choose groups…`;
    try {
      // HS2-4H6XJ1: each ticket gets its own group; a large selection is asked about in chunks.
      const assignments: AutomaticGroupAssignment[] = [];
      for (let start = 0; start < rows.length; start += AUTOMATIC_GROUP_TICKET_LIMIT) {
        const chunk = rows.slice(start, start + AUTOMATIC_GROUP_TICKET_LIMIT),
          answered = await askInOrder(current, candidates, chunk, known);
        if (!Array.isArray(answered)) {
          showToast(failureToast(answered));
          return false;
        }
        assignments.push(...answered);
      }
      // The project may have changed while the AI was thinking; never write into another one.
      if (project()?.id !== current.id) return false;
      if (assignments.length === 0) {
        showToast(`${label} found no fitting group for ${plural(targets.length)}; no group was changed.`);
        return false;
      }
      // One write per group: existing groups by id, new names created once and shared.
      const existing = new Map<string, { name: string; keys: string[] }>(),
        created = new Map<string, { name: string; keys: string[] }>();
      for (const { slug, proposal } of assignments) {
        const target = proposal.kind === 'existing' ? existing : created,
          key = proposal.kind === 'existing' ? proposal.id : ticketGroupNameKey(proposal.name),
          entry = target.get(key) ?? { name: proposal.name, keys: [] };
        entry.keys.push(...(keysBySlug.get(slug) ?? []));
        target.set(key, entry);
      }
      const applied: string[] = [];
      for (const [id, entry] of existing)
        if (await assignExisting(entry.keys, id)) applied.push(`${plural(entry.keys.length)} to “${entry.name}”`);
      for (const entry of created.values()) {
        try {
          const group = await assignNew(entry.name, entry.keys);
          applied.push(`${plural(entry.keys.length)} to new “${group.name}”`);
        } catch (failure) {
          showToast(`Automatic grouping could not create “${entry.name}”: ${failureMessage(failure)}`);
        }
      }
      if (applied.length === 0) return false;
      const unmatched = targets.length - assignments.length;
      showToast(`Added ${applied.join(', ')}.${unmatched > 0 ? ` ${plural(unmatched)} fit no group.` : ''}`);
      return true;
    } finally {
      busy.value = undefined;
    }
  }

  return { run, claimTurnEvent };
}
