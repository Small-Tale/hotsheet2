import { isTicketActivelyWorkedOn } from './active-ticket-work';
import type { MilestoneSearchSummary, TicketRow } from './api';
import {
  type InlineSearchToken,
  parseDueBound,
  SEARCH_LIFECYCLE_PATTERN,
  type SearchDueBound,
  type SearchLifecycle,
  STORE_SEARCH_LIFECYCLES,
  storeDueBefore,
  ticketTypeKey,
  tokenFromRaw,
} from './inline-search';
import { dueDeadlineMs } from './milestone-due';
import { creatorMatches, isAiInitiatedCreator } from './ticket-creator';
import { ticketGroupMatchesSearch } from './ticket-group-state';
import { ticketGroupValue } from './ticket-groups';

const normalized = (value: string) => value.trim().toLowerCase();
type SearchExpression =
  | { kind: 'term'; value: string }
  | { kind: 'not'; value: SearchExpression }
  | { kind: 'and' | 'or'; left: SearchExpression; right: SearchExpression };
type Lexeme = { kind: 'term' | 'and' | 'or' | 'not' | 'left' | 'right'; value: string };
const CLOSED_STATUSES: readonly string[] = ['completed', 'verified', 'archive'];
/**
 * HS2-C7917F: closed means a terminal status or a recorded close outcome. Closing a Backlog
 * ticket keeps its status and records only the outcome, so status alone misses it; the server's
 * `lifecycle.rs` `TicketLifecycle::Closed` applies the same rule.
 */
const isClosedTicket = (ticket: TicketRow) =>
  Boolean(ticket.close_reason) || CLOSED_STATUSES.includes(ticket.status ?? '');
const hasStatus =
  (...statuses: string[]) =>
  (ticket: TicketRow) =>
    statuses.includes(ticket.status ?? '');
/** A candidate from a hosted Git ticket store counts once it is Started and awaiting feedback. */
export function matchesHostedWaitingTicket(ticket: { status?: string | null; feedback_needed?: boolean }): boolean {
  return ticket.status === 'started' && ticket.feedback_needed === true;
}
/** One predicate per supported `is:` value; the Record type keeps it exhaustive (HS2-2GCMY1). */
const lifecyclePredicates: Record<SearchLifecycle, (ticket: TicketRow, now: number) => boolean> = {
  // HS2-BZQ5V6: a ticket an AI created for a person is not AI-created.
  'ai-created': (ticket) => isAiInitiatedCreator(ticket.created_by),
  'up-next': (ticket) => ticket.up_next,
  active: (ticket, now) => isTicketActivelyWorkedOn(ticket, now),
  'needs-review': (ticket) => ticket.needs_review ?? ticket.feedback_needed,
  // HS2-15TCAN: the workspace resolver proves Git-source membership before applying the predicate.
  'waiting-on-you': () => false,
  // HS2-2GCMY1: blocked means a non-empty blocked reason, as on the server.
  blocked: (ticket) => Boolean(ticket.blocked_reason?.trim()),
  open: hasStatus('not_started', 'started'),
  closed: isClosedTicket,
  duplicate: (ticket) => ticket.close_reason === 'duplicate',
  'not-started': hasStatus('not_started'),
  started: hasStatus('started'),
  completed: hasStatus('completed'),
  verified: hasStatus('verified'),
  backlog: hasStatus('backlog'),
  backlogged: hasStatus('backlog'),
  archived: hasStatus('archive'),
};
/**
 * What `milestone:` titles, `due:` and `is:overdue` read beyond the row (HS2-SV5CM3): the checkout's
 * milestones and the project time zone, from `GET /checkouts/{c}/milestones`. Without it a title
 * matches nothing, only a ticket's own due date counts, and the zone is UTC, as on the server.
 */
export interface SearchMilestoneContext {
  readonly milestones: readonly MilestoneSearchSummary[];
  readonly timeZone: string;
}
const VALID_DUE = /^\d{4}-\d{2}-\d{2}$/;
const validDue = (value: string | undefined) =>
  value !== undefined && VALID_DUE.test(value) && dueDeadlineMs(value, 'UTC') !== undefined ? value : undefined;
const milestoneTitleKey = (title: string) => title.trim().split(/\s+/u).join(' ').toLowerCase();
/**
 * The ticket's effective due date: the earlier of its own date and its milestone's while that milestone
 * is open or conflicted (`milestone_rollup.rs` `effective_due_on`, docs/38 §38.3).
 */
export function effectiveDueOn(
  ticket: Pick<TicketRow, 'due_on' | 'milestone'>,
  context?: SearchMilestoneContext,
): string | undefined {
  const own = validDue(ticket.due_on),
    milestone = ticket.milestone ? context?.milestones.find((each) => each.id === ticket.milestone) : undefined,
    lent =
      milestone && (milestone.state === 'open' || milestone.state === 'conflicted')
        ? validDue(milestone.due_on)
        : undefined;
  return own && lent ? (own < lent ? own : lent) : (own ?? lent);
}
const compareDue = (op: SearchDueBound['op'], order: number) =>
  op === '<' ? order < 0 : op === '<=' ? order <= 0 : op === '>' ? order > 0 : order >= 0;
function dueMatches(ticket: TicketRow, bound: SearchDueBound, now: number, context?: SearchMilestoneContext) {
  const due = effectiveDueOn(ticket, context);
  if (!due) return false;
  if (!('days' in bound)) return compareDue(bound.op, due < bound.date ? -1 : due > bound.date ? 1 : 0);
  const deadline = dueDeadlineMs(due, context?.timeZone ?? 'UTC');
  if (deadline === undefined) return false;
  const limit = now + bound.days * 86_400_000;
  return compareDue(bound.op, Math.sign(deadline - limit));
}
/** `is:overdue`: open work as the roll-up counts it, whose effective due deadline has passed. */
function isOverdue(ticket: TicketRow, now: number, context?: SearchMilestoneContext) {
  if (!['not_started', 'started', 'backlog'].includes(ticket.status ?? '') || ticket.close_reason) return false;
  const due = effectiveDueOn(ticket, context),
    deadline = due ? dueDeadlineMs(due, context?.timeZone ?? 'UTC') : undefined;
  return deadline !== undefined && now > deadline;
}
function milestoneMatches(ticket: TicketRow, value: string, context?: SearchMilestoneContext) {
  if (!ticket.milestone) return false;
  if (ticket.milestone === value) return true;
  const milestone = context?.milestones.find((each) => each.id === ticket.milestone);
  return Boolean(milestone?.named && milestoneTitleKey(milestone.title) === milestoneTitleKey(value));
}
const lifecyclePattern = new RegExp(`^is:(${SEARCH_LIFECYCLE_PATTERN})$`, 'i'),
  advancedLifecyclePattern = new RegExp(`(?:^|\\s)is:(?:${SEARCH_LIFECYCLE_PATTERN})(?=$|\\s|\\))`, 'i');

function lexSearchExpression(query: string): Lexeme[] {
  const result: Lexeme[] = [];
  let index = 0;
  while (index < query.length) {
    if (/\s/.test(query[index] ?? '')) {
      index += 1;
      continue;
    }
    if (query[index] === '(') {
      result.push({ kind: 'left', value: '(' });
      index += 1;
      continue;
    }
    if (query[index] === ')') {
      result.push({ kind: 'right', value: ')' });
      index += 1;
      continue;
    }
    if (query[index] === '"') {
      let value = '',
        closed = false;
      index += 1;
      while (index < query.length) {
        const character = query.charAt(index++);
        if (character === '\\' && index < query.length) {
          value += query.charAt(index++);
          continue;
        }
        if (character === '"') {
          closed = true;
          break;
        }
        value += character;
      }
      result.push({ kind: 'term', value: closed ? value : `"${value}` });
      continue;
    }
    const start = index;
    let quoted = false;
    while (index < query.length) {
      const character = query[index] ?? '';
      if (character === '\\' && quoted && index + 1 < query.length) {
        index += 2;
        continue;
      }
      if (character === '"') quoted = !quoted;
      if (!quoted && /[\s()]/.test(character)) break;
      index += 1;
    }
    const value = query.slice(start, index),
      keyword = value.toLowerCase();
    result.push({ kind: keyword === 'and' || keyword === 'or' || keyword === 'not' ? keyword : 'term', value });
  }
  return result;
}

function parseSearchExpression(query: string): SearchExpression | undefined {
  const lexemes = lexSearchExpression(query);
  if (!lexemes.length) return undefined;
  let cursor = 0;
  const primary = (): SearchExpression | undefined => {
    const token = lexemes.at(cursor);
    if (!token) return undefined;
    if (token.kind === 'term') {
      cursor += 1;
      return { kind: 'term', value: token.value };
    }
    if (token.kind === 'left') {
      cursor += 1;
      const value = or();
      if (!value || lexemes.at(cursor)?.kind !== 'right') return undefined;
      cursor += 1;
      return value;
    }
    return undefined;
  };
  const not = (): SearchExpression | undefined => {
    if (lexemes[cursor]?.kind === 'not') {
      cursor += 1;
      const value = not();
      return value ? { kind: 'not', value } : undefined;
    }
    return primary();
  };
  const and = (): SearchExpression | undefined => {
    let left = not();
    if (!left) return undefined;
    for (let next = lexemes[cursor]; next && next.kind !== 'right' && next.kind !== 'or'; next = lexemes[cursor]) {
      if (next.kind === 'and') cursor += 1;
      const right = not();
      if (!right) return undefined;
      left = { kind: 'and', left, right };
    }
    return left;
  };
  const or = (): SearchExpression | undefined => {
    let left = and();
    if (!left) return undefined;
    while (lexemes[cursor]?.kind === 'or') {
      cursor += 1;
      const right = and();
      if (!right) return undefined;
      left = { kind: 'or', left, right };
    }
    return left;
  };
  const expression = or();
  return expression && cursor === lexemes.length ? expression : undefined;
}

function ticketContains(ticket: TicketRow, value: string) {
  const needle = normalized(value);
  return (
    Boolean(needle) &&
    [
      ticket.slug,
      ticket.native_id,
      ticket.qualified_id,
      ticket.title,
      ticket.details ?? '',
      ...ticket.tags,
      ...(ticket.notes ?? []).map((note) => note.text),
    ].some((field) => normalized(field).includes(needle))
  );
}
function matchesTerm(ticket: TicketRow, value: string, now: number, context?: SearchMilestoneContext) {
  const tag = value.match(/^tag:("(?:\\.|[^"])*"|\S+)$/i);
  if (tag) {
    const raw = tag[1] ?? '',
      name = raw.startsWith('"') ? raw.slice(1, -1).replaceAll('\\"', '"') : raw;
    return ticket.tags.some((item) => normalized(item) === normalized(name));
  }
  // HS2-44W3TP: group terms read the row itself, so they need no provider lookup.
  const group = value.match(/^group:("(?:\\.|[^"])*"|\S+)$/i);
  if (group) {
    const raw = group[1] ?? '',
      name = raw.startsWith('"') ? raw.slice(1, -1).replaceAll('\\"', '"') : raw;
    // HS2-9KZSD4: a group term names the group's display name through the registry, or its id.
    return ticketGroupMatchesSearch(ticketGroupValue(ticket), name);
  }
  if (/^has:group$/i.test(value)) return ticketGroupValue(ticket) !== undefined;
  const token = tokenFromRaw(value);
  // HS2-Q5RDD1: `type:` (alias `category:`) compares the row's category id.
  if (token?.kind === 'type') return ticketTypeKey(ticket.category ?? '') === token.value;
  if (token?.kind === 'created-by') return creatorMatches(ticket.created_by, token.value);
  // HS2-QZQQAD: the stored priority; a row without one has the default, as in Rust.
  if (token?.kind === 'priority') return (ticket.priority ?? 'default') === token.value;
  // HS2-SV5CM3: milestone and due terms read the row's milestone id and due dates.
  if (token?.kind === 'milestone') return milestoneMatches(ticket, token.value, context);
  if (token?.kind === 'has' && token.value === 'milestone') return Boolean(ticket.milestone);
  if (token?.kind === 'due') return dueMatches(ticket, token.bound, now, context);
  if (token?.kind === 'overdue') return isOverdue(ticket, now, context);
  if (!/^is:./i.test(value)) return ticketContains(ticket, value);
  const state = lifecyclePattern.exec(value)?.[1]?.toLowerCase() as SearchLifecycle | undefined;
  return state ? lifecyclePredicates[state](ticket, now) : false;
}
type StructuredTerm = Extract<InlineSearchToken, { kind: 'has' | 'attachment' | 'date' | 'is' }>;
function structuredTerm(value: string): StructuredTerm | undefined {
  const token = tokenFromRaw(value);
  if (token?.kind === 'has' && (token.value === 'group' || token.value === 'milestone')) return undefined;
  if (token?.kind === 'is' && token.value === 'waiting-on-you') return token;
  return token?.kind === 'has' || token?.kind === 'attachment' || token?.kind === 'date' ? token : undefined;
}
export function structuredSearchTerms(query: string): StructuredTerm[] {
  const expression = parseSearchExpression(query),
    terms = new Map<string, StructuredTerm>();
  const visit = (node: SearchExpression): void => {
    if (node.kind === 'term') {
      const term = structuredTerm(node.value);
      if (term) terms.set(term.raw, term);
    } else if (node.kind === 'not') visit(node.value);
    else {
      visit(node.left);
      visit(node.right);
    }
  };
  if (expression) visit(expression);
  return [...terms.values()];
}
export type StructuredTermResolver = (ticket: TicketRow, term: StructuredTerm) => boolean;
function evaluateSearchExpression(
  ticket: TicketRow,
  expression: SearchExpression,
  now: number,
  resolve?: StructuredTermResolver,
  context?: SearchMilestoneContext,
): boolean {
  const evaluate = (node: SearchExpression) => evaluateSearchExpression(ticket, node, now, resolve, context);
  switch (expression.kind) {
    case 'term':
      if (resolve) {
        const term = structuredTerm(expression.value);
        if (term) return resolve(ticket, term);
      }
      return matchesTerm(ticket, expression.value, now, context);
    case 'not':
      return !evaluate(expression.value);
    case 'and':
      return evaluate(expression.left) && evaluate(expression.right);
    case 'or':
      return evaluate(expression.left) || evaluate(expression.right);
  }
}
export function usesBooleanSearchExpression(query: string) {
  return /(?:^|[\s(])(?:AND|OR|NOT)(?=$|[\s)])|[()]/i.test(query);
}
/** `is:overdue` and `due:` terms, which only the local evaluator reads in full (HS2-SV5CM3). */
const dueTermPattern = /(?:^|[\s(])(?:is:overdue|due:\S+)(?=$|[\s)])/i;
/** HS2-F3WJ5Z: `created-by:` has no structured index filter, so it travels as `expr`. */
const creatorTermPattern = /(?:^|[\s(])created-by:\S/i;
export function usesAdvancedSearchExpression(query: string) {
  return (
    usesBooleanSearchExpression(query) ||
    advancedLifecyclePattern.test(query) ||
    dueTermPattern.test(query) ||
    usesCreatorSearch(query)
  );
}
/**
 * Whether a search names a ticket creator (HS2-F3WJ5Z). The host evaluates it from the whole
 * `expr`; an older host refuses it and the rows, which carry `created_by`, are matched locally.
 */
export function usesCreatorSearch(query: string): boolean {
  return (
    creatorTermPattern.test(query) &&
    lexSearchExpression(query).some(
      (lexeme) => lexeme.kind === 'term' && tokenFromRaw(lexeme.value)?.kind === 'created-by',
    )
  );
}
/** Branch terms need the checkout's observed Git refs and cannot be evaluated from ticket rows. */
export function usesRepositoryBranchSearch(query: string): boolean {
  return lexSearchExpression(query).some(
    (lexeme) => lexeme.kind === 'term' && tokenFromRaw(lexeme.value)?.kind === 'branch',
  );
}
/** Whether a search reads milestone titles or due dates, so the evaluator needs the milestone listing. */
export function usesMilestoneSearchContext(query: string) {
  return /(?:^|[\s(])(?:milestone:\S|due:\S|is:overdue(?=$|[\s)]))/i.test(query);
}
/**
 * HS2-VGPV7R: the text the server still has to match once every `is:` term runs in its
 * index, or `undefined` when the search needs the local evaluator: Boolean operators, or
 * an `is:` value only the client can evaluate (`active`, `waiting-on-you`). The pushed
 * terms travel as `is=` (`tokenQuery`); the remaining words keep the server text filter.
 */
/** Whether a search still has terms only the client can evaluate (HS2-VGPV7R). */
export function needsLocalSearchEvaluation(query: string) {
  return usesAdvancedSearchExpression(query) && storeSearchText(query) === undefined;
}
export function storeSearchText(query: string): string | undefined {
  if (usesBooleanSearchExpression(query) || usesCreatorSearch(query)) return undefined;
  const terms = /(^|\s)is:(\S+)(?=\s|$)/gi,
    states = [...query.matchAll(terms)].map((match) => (match[2] ?? '').toLowerCase());
  // A known value the store cannot evaluate needs the local evaluator; an unknown one is plain text.
  if (states.some((state) => lifecyclePattern.test(`is:${state}`) && !isStoreLifecycle(state))) return undefined;
  // HS2-SV5CM3: `is:overdue` and a `due:` bound the index cannot take (`due_before` is inclusive) stay local.
  if (/(^|\s)is:overdue(?=\s|$)/i.test(query)) return undefined;
  const dues = /(^|\s)due:(\S+)(?=\s|$)/gi,
    bounds = [...query.matchAll(dues)].map((match) => parseDueBound(match[2] ?? ''));
  if (bounds.some((bound) => bound && storeDueBefore(bound) === undefined)) return undefined;
  return query
    .replace(terms, (match, lead: string, value: string) => (isStoreLifecycle(value.toLowerCase()) ? lead : match))
    .replace(dues, (match, lead: string, value: string) => (parseDueBound(value) ? lead : match))
    .replace(/\s+/g, ' ')
    .trim();
}
const isStoreLifecycle = (value: string) => STORE_SEARCH_LIFECYCLES.includes(value as SearchLifecycle);
export function matchesSearchExpression(
  ticket: TicketRow,
  query: string,
  now = Date.now(),
  resolve?: StructuredTermResolver,
  context?: SearchMilestoneContext,
) {
  const expression = parseSearchExpression(query);
  return expression
    ? evaluateSearchExpression(ticket, expression, now, resolve, context)
    : ticketContains(ticket, query);
}
export async function collectMatchingSearchPages<T>(
  first: { items: T[]; next_cursor?: string },
  load: (cursor: string) => Promise<{ items: T[]; next_cursor?: string }>,
  matches: (item: T) => boolean,
  current: () => boolean = () => true,
): Promise<T[] | undefined> {
  const result: T[] = [],
    seen = new Set<string>();
  let page = first;
  while (current()) {
    result.push(...page.items.filter(matches));
    const cursor = page.next_cursor;
    if (!cursor) return result;
    if (seen.has(cursor)) throw new Error('Search pagination returned a repeated cursor.');
    seen.add(cursor);
    page = await load(cursor);
  }
  return undefined;
}
/** Inline search filters only expressions the provider cannot represent directly. */
export function filterAdvancedSearchResults(
  rows: TicketRow[],
  query: string,
  resolve?: StructuredTermResolver,
  context?: SearchMilestoneContext,
) {
  const advanced = usesAdvancedSearchExpression(query);
  const now = Date.now();
  return rows.filter((ticket) => !advanced || matchesSearchExpression(ticket, query, now, resolve, context));
}
