import { isTicketActivelyWorkedOn } from './active-ticket-work';
import type { TicketRow } from './api';
import {
  type InlineSearchToken,
  SEARCH_LIFECYCLE_PATTERN,
  type SearchLifecycle,
  STORE_SEARCH_LIFECYCLES,
  ticketTypeKey,
  tokenFromRaw,
} from './inline-search';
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
export function matchesHostedWaitingTicket(ticket: Pick<TicketRow, 'status' | 'feedback_needed'>): boolean {
  return ticket.status === 'started' && ticket.feedback_needed;
}
/** One predicate per supported `is:` value; the Record type keeps it exhaustive (HS2-2GCMY1). */
const lifecyclePredicates: Record<SearchLifecycle, (ticket: TicketRow, now: number) => boolean> = {
  'ai-created': (ticket) => ticket.created_by?.role === 'ai',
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
const lifecyclePattern = new RegExp(`^is:(${SEARCH_LIFECYCLE_PATTERN})$`, 'i'),
  advancedLifecyclePattern = new RegExp(`(?:^|\\s)is:(?:${SEARCH_LIFECYCLE_PATTERN})(?=$|\\s|\\))`, 'i');

function lexSearchExpression(query: string): Lexeme[] {
  const result: Lexeme[] = [];
  let index = 0;
  while (index < query.length) {
    if (/\s/.test(query[index])) {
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
        const character = query[index++];
        if (character === '\\' && index < query.length) {
          value += query[index++];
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
      const character = query[index];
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
    while (cursor < lexemes.length && lexemes[cursor].kind !== 'right' && lexemes[cursor].kind !== 'or') {
      if (lexemes[cursor].kind === 'and') cursor += 1;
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
function matchesTerm(ticket: TicketRow, value: string, now: number) {
  const tag = value.match(/^tag:("(?:\\.|[^"])*"|\S+)$/i);
  if (tag) {
    const raw = tag[1],
      name = raw.startsWith('"') ? raw.slice(1, -1).replaceAll('\\"', '"') : raw;
    return ticket.tags.some((item) => normalized(item) === normalized(name));
  }
  // HS2-44W3TP: group terms read the row itself, so they need no provider lookup.
  const group = value.match(/^group:("(?:\\.|[^"])*"|\S+)$/i);
  if (group) {
    const raw = group[1],
      name = raw.startsWith('"') ? raw.slice(1, -1).replaceAll('\\"', '"') : raw;
    // HS2-9KZSD4: a group term names the group's display name through the registry, or its id.
    return ticketGroupMatchesSearch(ticketGroupValue(ticket), name);
  }
  if (/^has:group$/i.test(value)) return ticketGroupValue(ticket) !== undefined;
  // HS2-Q5RDD1: `type:` (alias `category:`) compares the row's category id.
  const type = tokenFromRaw(value);
  if (type?.kind === 'type') return ticketTypeKey(ticket.category ?? '') === type.value;
  if (!/^is:./i.test(value)) return ticketContains(ticket, value);
  const state = lifecyclePattern.exec(value)?.[1].toLowerCase() as SearchLifecycle | undefined;
  return state ? lifecyclePredicates[state](ticket, now) : false;
}
type StructuredTerm = Extract<InlineSearchToken, { kind: 'has' | 'attachment' | 'date' | 'is' }>;
function structuredTerm(value: string): StructuredTerm | undefined {
  const token = tokenFromRaw(value);
  if (token?.kind === 'has' && token.value === 'group') return undefined;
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
): boolean {
  switch (expression.kind) {
    case 'term':
      if (resolve) {
        const term = structuredTerm(expression.value);
        if (term) return resolve(ticket, term);
      }
      return matchesTerm(ticket, expression.value, now);
    case 'not':
      return !evaluateSearchExpression(ticket, expression.value, now, resolve);
    case 'and':
      return (
        evaluateSearchExpression(ticket, expression.left, now, resolve) &&
        evaluateSearchExpression(ticket, expression.right, now, resolve)
      );
    case 'or':
      return (
        evaluateSearchExpression(ticket, expression.left, now, resolve) ||
        evaluateSearchExpression(ticket, expression.right, now, resolve)
      );
  }
}
export function usesBooleanSearchExpression(query: string) {
  return /(?:^|[\s(])(?:AND|OR|NOT)(?=$|[\s)])|[()]/i.test(query);
}
export function usesAdvancedSearchExpression(query: string) {
  return usesBooleanSearchExpression(query) || advancedLifecyclePattern.test(query);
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
  if (usesBooleanSearchExpression(query)) return undefined;
  const terms = /(^|\s)is:(\S+)(?=\s|$)/gi,
    states = [...query.matchAll(terms)].map((match) => match[2].toLowerCase());
  // A known value the store cannot evaluate needs the local evaluator; an unknown one is plain text.
  if (states.some((state) => lifecyclePattern.test(`is:${state}`) && !isStoreLifecycle(state))) return undefined;
  return query
    .replace(terms, (match, lead: string, value: string) => (isStoreLifecycle(value.toLowerCase()) ? lead : match))
    .replace(/\s+/g, ' ')
    .trim();
}
const isStoreLifecycle = (value: string) => STORE_SEARCH_LIFECYCLES.includes(value as SearchLifecycle);
export function matchesSearchExpression(
  ticket: TicketRow,
  query: string,
  now = Date.now(),
  resolve?: StructuredTermResolver,
) {
  const expression = parseSearchExpression(query);
  return expression ? evaluateSearchExpression(ticket, expression, now, resolve) : ticketContains(ticket, query);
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
export function filterAdvancedSearchResults(rows: TicketRow[], query: string, resolve?: StructuredTermResolver) {
  const advanced = usesAdvancedSearchExpression(query);
  const now = Date.now();
  return rows.filter((ticket) => !advanced || matchesSearchExpression(ticket, query, now, resolve));
}
