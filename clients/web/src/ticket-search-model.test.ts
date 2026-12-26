import { describe, expect, it } from 'vitest';

import { tokenFromRaw } from './inline-search';
import { defined } from './test-defined';
import {
  createTicketSearchModel,
  inlineSearchTokens,
  quoteRelativeDates,
  replaceTicketSearch,
  TICKET_SEARCH_TAG_SUGGESTION_LIMIT,
  ticketSearchRules,
} from './ticket-search-model';

const tags = ['client', 'Docs', 'needs design', 'server', 'a1', 'a2', 'a3', 'a4', 'a5', 'a6', 'a7', 'a8', 'a9'];

describe('ticket search model (HS2-5JXBQY)', () => {
  it('parses every ticket token kind through the app parser and projects chips back as inline tokens', () => {
    const model = createTicketSearchModel({ tags: () => tags });
    model.edit({
      query:
        '(client OR server) AND NOT is:archived tag:"needs design" has:commit attachment:*.png created-after:2026-09-01 ',
      tokens: [],
    });
    expect(model.state.value.query).toBe('(client OR server) AND NOT     ');
    expect(inlineSearchTokens(model.state.value)).toEqual([
      { ...tokenFromRaw('is:archived'), offset: 27 },
      { ...tokenFromRaw('tag:"needs design"'), offset: 28 },
      { ...tokenFromRaw('has:commit'), offset: 29 },
      { ...tokenFromRaw('attachment:*.png'), offset: 30 },
      { ...tokenFromRaw('created-after:2026-09-01'), offset: 31 },
    ]);
    // Invalid values stay text, exactly as the app parser leaves them.
    model.replace({ query: 'is:nope has:nothing created-before:someday ', tokens: [] });
    expect(model.state.value.tokens).toEqual([]);
  });

  it('suggests project tags for the trailing tag: prefix, excluding committed chips and capping the list', () => {
    const model = createTicketSearchModel({ tags: () => tags });
    model.edit({ query: 'tag:client ', tokens: [] });
    model.edit({ query: 'tag:', tokens: model.state.value.tokens });
    const values = model.suggestions.value.map((item) => item.value);
    expect(values).not.toContain('tag:client');
    expect(values).toHaveLength(TICKET_SEARCH_TAG_SUGGESTION_LIMIT);
    model.edit({ query: 'tag:"nee', tokens: model.state.value.tokens });
    expect(model.suggestions.value).toEqual([{ value: 'tag:"needs design"', label: 'tag:"needs design"' }]);
    model.edit({ query: 'tag:d', tokens: model.state.value.tokens });
    expect(model.suggestions.value).toEqual([{ value: 'tag:Docs', label: 'tag:Docs' }]);
    model.choose('tag:Docs');
    expect(inlineSearchTokens(model.state.value).map((token) => token.raw)).toEqual(['tag:client', 'tag:Docs']);
  });

  it('quotes the documented relative date syntax so Kerf commits it as one chip', () => {
    expect(quoteRelativeDates('updated-after:4h ago words')).toBe('updated-after:"4h ago" words');
    expect(quoteRelativeDates('(created-before:2 d ago)')).toBe('(created-before:"2 d ago")');
    expect(quoteRelativeDates('updated-after:4h agoish')).toBe('updated-after:4h agoish');
    expect(quoteRelativeDates('updated-after:4h ag')).toBe('updated-after:4h ag');
    const model = createTicketSearchModel({ tags: () => tags });
    model.submit({ query: 'parser updated-after:4h ago', tokens: [] });
    const [token] = inlineSearchTokens(model.state.value);
    expect(model.state.value.query).toBe('parser ');
    expect(token?.kind).toBe('date');
    expect(token?.raw).toBe('updated-after:"4h ago"');
    expect(model.state.value.tokens[0]?.label).toBe('updated after 4h ago');
  });

  it('labels a date-helper commit in the locale date format, like every other path to that chip (HS2-074E0P)', () => {
    const model = createTicketSearchModel({ tags: () => tags }),
      localized = new Intl.DateTimeFormat(undefined, { dateStyle: 'short', timeStyle: 'short' }).format(
        new Date(2026, 8, 1, 11, 5),
      );
    model.edit({ query: 'parser created-after:', tokens: [] });
    model.commit('2026-09-01T11:05');
    const [chip] = model.state.value.tokens;
    expect(chip?.value).toBe('created-after:2026-09-01T11:05');
    expect(chip?.label).toBe(`created after ${localized}`);
    // A typed filter, a restored query, and the app projection all agree on the label.
    expect(inlineSearchTokens(model.state.value)[0]?.label).toBe(defined(chip).label);
    model.clear();
    model.edit({ query: 'created-after:2026-09-01T11:05 ', tokens: [] });
    expect(model.state.value.tokens[0]?.label).toBe(defined(chip).label);
    replaceTicketSearch(model, 'created-after:2026-09-01T11:05 parser');
    expect(model.state.value.tokens[0]?.label).toBe(defined(chip).label);
    // A relative value keeps the text the person wrote.
    model.clear();
    model.edit({ query: 'created-after:', tokens: [] });
    model.commit('4h ago');
    expect(model.state.value.tokens[0]?.label).toBe('created after 4h ago');
  });

  it('replaces from plain text through the app parser and runs the clear hook', () => {
    let cleared = 0;
    const model = createTicketSearchModel({
      tags: () => tags,
      onClear: () => {
        cleared += 1;
      },
    });
    replaceTicketSearch(model, 'before is:active after tag:client');
    expect(model.state.value.query).toBe('before  after ');
    expect(inlineSearchTokens(model.state.value).map((token) => token.raw)).toEqual(['is:active', 'tag:client']);
    expect(model.editorRevision.value).toBe(1);
    model.clear();
    expect(cleared).toBe(1);
    expect(model.state.value).toEqual({ query: '', tokens: [] });
    expect(model.editorRevision.value).toBe(2);
  });

  it('accepts repeated empty and refill edits through the live controlled model (HS2-GRAQ2K)', () => {
    const model = createTicketSearchModel({ tags: () => tags });
    for (const raw of ['tag:server', 'is:started', 'tag:client', 'is:active']) {
      model.edit({ query: '', tokens: [] });
      expect(model.state.value).toEqual({ query: '', tokens: [] });
      model.edit({ query: '', tokens: [] });
      model.edit({ query: `refilled ${raw} `, tokens: [] });
      expect(model.state.value.query).toBe('refilled ');
      expect(inlineSearchTokens(model.state.value).map((token) => token.raw)).toEqual([raw]);
    }
  });

  it('completes group: from project groups and commits group chips (HS2-44W3TP)', () => {
    const groups = ['Board drag & drop', 'Search syntax'],
      model = createTicketSearchModel({ tags: () => tags, groups: () => groups });
    model.edit({ query: 'group:', tokens: [] });
    expect(model.suggestions.value.map((item) => item.label)).toEqual([
      'group:"Board drag & drop"',
      'group:"Search syntax"',
    ]);
    model.edit({ query: 'group:"sea', tokens: [] });
    expect(model.suggestions.value.map((item) => item.label)).toEqual(['group:"Search syntax"']);
    model.edit({ query: 'group:"search  SYNTAX" has:group ', tokens: [] });
    // The chip keeps the typed casing with whitespace normalized; matching is case-insensitive.
    expect(inlineSearchTokens(model.state.value).map((token) => token.raw)).toEqual([
      'group:"search SYNTAX"',
      'has:group',
    ]);
    // An unknown group still commits, so a search for it reports no results rather than plain text.
    const plain = createTicketSearchModel({ tags: () => tags });
    plain.edit({ query: 'group:missing ', tokens: [] });
    expect(inlineSearchTokens(plain.state.value).map((token) => token.raw)).toEqual(['group:missing']);
    expect(plain.suggestions.value).toEqual([]);
  });
});

describe('priority: search rules (HS2-QZQQAD)', () => {
  const rule = ticketSearchRules(() => []).find((item) => item.name === 'priority')!;
  const state = { query: '', tokens: [] } as unknown as Parameters<NonNullable<typeof rule.suggest>>[1];
  it('completes the stored priorities by prefix, highest first', () => {
    expect(rule.suggest!('', state)).toEqual(
      ['highest', 'high', 'default', 'low', 'lowest'].map((value) => ({ value, label: `priority:${value}` })),
    );
    expect(rule.suggest!('Lo', state)).toEqual([
      { value: 'low', label: 'priority:low' },
      { value: 'lowest', label: 'priority:lowest' },
    ]);
  });
  it('parses a known priority, names urgent as highest, and leaves other values unparsed', () => {
    expect(rule.parse!('default')).toBe('default');
    expect(rule.parse!('Urgent')).toBe('highest');
    expect(rule.parse!('soon')).toBeUndefined();
  });
});

describe('type: search rules (HS2-Q5RDD1)', () => {
  const rule = (name: string, types?: () => readonly string[]) =>
    ticketSearchRules(
      () => [],
      () => [],
      types,
    ).find((item) => item.name === name)!;
  const state = { query: '', tokens: [] } as unknown as Parameters<NonNullable<ReturnType<typeof rule>['suggest']>>[1];
  it('completes built-in categories by normalized prefix', () => {
    expect(rule('type').suggest!('Requirement-', state)).toEqual([
      { value: 'requirement_change', label: 'type:requirement_change' },
    ]);
    expect(rule('type').suggest!('b', state)).toEqual([{ value: 'bug', label: 'type:bug' }]);
  });
  it('completes the categories a project supplies and parses the category alias to the same id', () => {
    expect(rule('type', () => ['chore', 'bug']).suggest!('c', state)).toEqual([
      { value: 'chore', label: 'type:chore' },
    ]);
    expect(rule('type').parse!('Bug')).toBe('bug');
    expect(rule('category').parse!('requirement change')).toBe('requirement_change');
  });
});

describe('milestone and due search rules (HS2-SV5CM3)', () => {
  const rules = ticketSearchRules(
    () => [],
    () => [],
    undefined,
    () => ['1.0 Stable', 'Beta'],
  );
  const rule = (name: string) => rules.find((item) => item.name === name)!;
  const state = { query: '', tokens: [] } as unknown as Parameters<NonNullable<ReturnType<typeof rule>['suggest']>>[1];
  it('completes milestone titles by prefix, quoting titles with spaces', () => {
    expect(rule('milestone').suggest!('1.', state)).toEqual([{ value: '1.0 Stable', label: 'milestone:"1.0 Stable"' }]);
    expect(rule('milestone').suggest!('"b', state)).toEqual([{ value: 'Beta', label: 'milestone:Beta' }]);
    expect(rule('milestone').parse!('01M8Z61P9Y')).toBe('01M8Z61P9Y');
  });
  it('parses due bounds and is:overdue through the shared parser', () => {
    expect(rule('due').parse!('<=7D')).toBe('<=7d');
    expect(rule('due').parse!('2026-12-01')).toBeUndefined();
    expect(rule('is').parse!('overdue')).toBe('overdue');
    expect(rule('is').parse!('started')).toBe('started');
    expect(rule('is').parse!('nope')).toBeUndefined();
  });
  it('commits typed milestone and due chips in a managed model', () => {
    const model = createTicketSearchModel({ tags: () => [] });
    model.edit({ query: 'milestone:"1.0 Stable" due:<=2026-12-01 is:overdue ', tokens: [] });
    expect(inlineSearchTokens(model.state.value).map((token) => token.raw)).toEqual([
      'milestone:"1.0 Stable"',
      'due:<=2026-12-01',
      'is:overdue',
    ]);
  });
});
