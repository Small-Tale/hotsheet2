import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import {
  storeSearchText,
  usesAdvancedSearchExpression,
  usesCreatorSearch,
  usesRepositoryBranchSearch,
} from './advanced-search';
import {
  consumeSearchToken,
  consumeSearchTokens,
  dateTokenFromInput,
  effectiveSearch,
  inlineSearchParts,
  orderedSearchText,
  parseSearchDate,
  sameInlineSearchState,
  SEARCH_LIFECYCLES,
  SEARCH_PRIORITIES,
  searchDateLabel,
  searchPriority,
  tokenFromRaw,
  tokenQuery,
  toTokenSearchToken,
} from './inline-search';
import { defined } from './test-defined';

describe('inline advanced-search tokens', () => {
  it('supports quoted tags and attachment wildcards', () => {
    expect(tokenFromRaw('tag:"needs design"')).toMatchObject({ kind: 'tag', value: 'needs design' });
    expect(tokenFromRaw('attachment:*.png')).toMatchObject({ kind: 'attachment', value: '*.png' });
    expect(tokenFromRaw('tag:"needs')).toBeUndefined();
    expect(tokenFromRaw('attachment:"screen shot')).toBeUndefined();
  });
  it('only consumes complete trailing tokens and preserves ordinary text', () => {
    expect(consumeSearchToken('parser tag:client ')).toMatchObject({
      text: 'parser',
      token: { kind: 'tag', value: 'client' },
    });
    expect(consumeSearchToken('tag:client')).toEqual({ text: 'tag:client' });
    expect(consumeSearchToken('tag:client', true)).toMatchObject({ text: '', token: { kind: 'tag' } });
    expect(consumeSearchToken('has:attachment ')).toMatchObject({
      text: '',
      token: { kind: 'has', value: 'attachment' },
    });
    expect(consumeSearchToken('is:up-next ')).toMatchObject({ text: '', token: { kind: 'is', value: 'up-next' } });
    expect(consumeSearchToken('is:needs-review ')).toMatchObject({
      text: '',
      token: { kind: 'is', value: 'needs-review' },
    });
    expect(tokenQuery([tokenFromRaw('is:needs-review')!])).toEqual({ is: 'needs-review' });
    expect(consumeSearchToken('is:active')).toEqual({ text: 'is:active' });
    expect(consumeSearchToken('is:active', true)).toMatchObject({ text: '', token: { kind: 'is', value: 'active' } });
    expect(consumeSearchToken('is:closed ')).toMatchObject({ text: '', token: { kind: 'is', value: 'closed' } });
    expect(consumeSearchToken('is:duplicate', true)).toMatchObject({
      text: '',
      token: { kind: 'is', value: 'duplicate' },
    });
    expect(consumeSearchToken('updated-after:4h ')).toEqual({ text: 'updated-after:4h ' });
    expect(consumeSearchToken('updated-after:4h ago ')).toMatchObject({
      text: '',
      token: { kind: 'date', raw: 'updated-after:4h ago' },
    });
    expect(consumeSearchToken('updated-after:2026/09/07', true)).toMatchObject({
      text: '',
      token: { kind: 'date', raw: 'updated-after:2026/09/07' },
    });
    expect(effectiveSearch('parser has:commit', [])).toMatchObject({
      text: 'parser',
      tokens: [{ kind: 'has', value: 'commit' }],
    });
    expect(effectiveSearch('', [tokenFromRaw('is:active')!])).toMatchObject({
      text: 'is:active',
      tokens: [{ kind: 'is', value: 'active' }],
    });
    expect(consumeSearchTokens('tag:h')).toMatchObject({ text: 'tag:h', tokens: [] });
    expect(consumeSearchTokens('tag:"hello ')).toMatchObject({ text: 'tag:"hello ', tokens: [] });
    expect(consumeSearchTokens('tag:"hello world" ')).toMatchObject({
      text: '',
      tokens: [{ kind: 'tag', value: 'hello world' }],
    });
    expect(consumeSearchTokens('tag:hello ')).toMatchObject({ text: '', tokens: [{ kind: 'tag', value: 'hello' }] });
  });
  it('keeps committed tokens ordered inside ordinary boolean text', () => {
    expect(consumeSearchTokens('NOT tag:client', true)).toMatchObject({
      text: 'NOT ',
      tokens: [{ raw: 'tag:client', offset: 4 }],
    });
    const parsed = consumeSearchTokens('NOT tag:client AND hello ');
    expect(parsed).toMatchObject({ text: 'NOT  AND hello ', tokens: [{ kind: 'tag', value: 'client', offset: 4 }] });
    expect(inlineSearchParts(parsed.text, parsed.tokens)).toEqual([
      { kind: 'text', value: 'NOT ' },
      { kind: 'token', token: expect.objectContaining({ raw: 'tag:client', offset: 4 }) },
      { kind: 'text', value: ' AND hello ' },
    ]);
    expect(orderedSearchText(parsed.text, parsed.tokens)).toBe('NOT tag:client AND hello');
    expect(effectiveSearch(parsed.text, parsed.tokens).text).toBe('NOT tag:client AND hello');
    const simple = consumeSearchTokens('tag:client ', true);
    expect(effectiveSearch(simple.text, simple.tokens).text).toBe('');
    const structured = consumeSearchTokens('has:attachment OR attachment:"annual report*.png"', true);
    expect(effectiveSearch(structured.text, structured.tokens).text).toBe(
      'has:attachment OR attachment:"annual report*.png"',
    );
    expect(effectiveSearch('NOT ', [{ ...tokenFromRaw('created-after:2026-01-01')!, offset: 4 }]).text).toBe(
      'NOT created-after:2026-01-01',
    );
    expect(inlineSearchParts('', [{ ...tokenFromRaw('tag:client')!, offset: 0 }])).toEqual([
      { kind: 'text', value: '' },
      { kind: 'token', token: expect.objectContaining({ raw: 'tag:client', offset: 0 }) },
      { kind: 'text', value: '' },
    ]);
  });
  it('recognizes unchanged editor state without relying on token identity', () => {
    const token = { ...tokenFromRaw('tag:client')!, offset: 4 };
    expect(sameInlineSearchState('find', [token], 'find', [{ ...token }])).toBe(true);
    expect(sameInlineSearchState('find', [token], 'find', [{ ...token, offset: 3 }])).toBe(false);
    expect(sameInlineSearchState('find', [token], 'other', [{ ...token }])).toBe(false);
  });
  it('normalizes machine-local and ISO dates across timezones and rejects impossible dates (HS2-8F6SN3)', () => {
    const localMorning = new Date(2026, 8, 1, 11, 5).toISOString();
    expect(parseSearchDate('09/01/2026 11:05 AM', 'en-US')).toBe(localMorning);
    expect(parseSearchDate('01/09/2026 23:05', 'en-GB')).toBe(new Date(2026, 8, 1, 23, 5).toISOString());
    expect(parseSearchDate('2026-09-01T11:05')).toBe(localMorning);
    expect(parseSearchDate('2026-09-01T11:05:00Z')).toBe('2026-09-01T11:05:00.000Z');
    expect(parseSearchDate('2026-09-01T11:05:00+09:00')).toBe('2026-09-01T02:05:00.000Z');
    expect(parseSearchDate('2026/09/07')).toBe(new Date(2026, 8, 7).toISOString());
    expect(parseSearchDate('4h ago', 'en-US', new Date('2026-09-01T12:00:00Z'))).toBe('2026-09-01T08:00:00.000Z');
    expect(parseSearchDate('31/02/2026', 'en-GB')).toBeUndefined();
  });
  it('labels date-picker tokens in the machine locale while keeping editable ISO syntax', () => {
    expect(dateTokenFromInput('created-after', '2026-09-01', '23:05', 'en-GB')).toMatchObject({
      kind: 'date',
      raw: 'created-after:2026-09-01T23:05',
      label: 'created after 01/09/2026, 23:05',
    });
    expect(dateTokenFromInput('created-after', '2026-09-01', '', 'en-US')).toMatchObject({
      raw: 'created-after:2026-09-01',
      label: 'created after 9/1/26',
    });
  });
  it('labels every local ISO date filter in the locale format and keeps other date text (HS2-074E0P)', () => {
    expect(searchDateLabel('created', 'after', '2026-09-01T11:05', 'en-US')).toBe('created after 9/1/26, 11:05 AM');
    expect(searchDateLabel('updated', 'before', '2026-09-01', 'en-GB')).toBe('updated before 01/09/2026');
    // Relative, zoned, locale-typed, and impossible dates read as written.
    expect(searchDateLabel('updated', 'after', '4h ago', 'en-US')).toBe('updated after 4h ago');
    expect(searchDateLabel('updated', 'after', '2026-09-01T11:05:00Z', 'en-US')).toBe(
      'updated after 2026-09-01T11:05:00Z',
    );
    expect(searchDateLabel('created', 'before', '09/01/2026', 'en-US')).toBe('created before 09/01/2026');
    expect(searchDateLabel('created', 'before', '2026-02-31', 'en-US')).toBe('created before 2026-02-31');
    // The typed filter and the date helper produce the same chip label.
    const helper = dateTokenFromInput('created-after', '2026-09-01', '11:05');
    expect(tokenFromRaw('created-after:2026-09-01T11:05')?.label).toBe(helper?.label);
    expect(tokenFromRaw('updated-after:"4h ago"')?.label).toBe('updated after 4h ago');
  });
  it('maps lifecycle and attachment tokens to structured server queries', () => {
    const tokens = [
      tokenFromRaw('has:attachment')!,
      tokenFromRaw('has:media-annotation')!,
      tokenFromRaw('has:commit')!,
      tokenFromRaw('attachment:*.png')!,
      tokenFromRaw('tag:"needs design"')!,
      tokenFromRaw('completed-after:2026-09-01')!,
    ];
    expect(tokenQuery(tokens)).toMatchObject({
      has_attachment: true,
      has_media_annotation: true,
      has_commit: true,
      attachment: '*.png',
      tags: 'needs design',
      completed_after: parseSearchDate('2026-09-01'),
    });
    expect(tokenQuery([tokenFromRaw('started-before:2026-09-01')!])).toMatchObject({
      status: 'started',
      updated_before: expect.any(String),
    });
    expect(tokenQuery([tokenFromRaw('is:duplicate')!])).toEqual({ is: 'duplicate' });
    expect(tokenQuery([tokenFromRaw('IS:AI-CREATED')!])).toEqual({ is: 'ai-created' });
    // HS2-VGPV7R: every store-evaluable state joins one `is=` conjunction with the other filters;
    // `waiting-on-you` stays client-evaluated (HS2-M9F08J pushed `active` down).
    expect(
      tokenQuery(
        [
          'is:started',
          'is:needs-review',
          'is:started',
          'is:active',
          'is:waiting-on-you',
          'group:orchestration',
          'tag:x',
        ].map((raw) => tokenFromRaw(raw)!),
      ),
    ).toEqual({ is: 'started,needs-review,active', group: 'orchestration', tags: 'x' });
    // HS2-Q5RDD1: `type:` (alias `category:`) names a category id and pushes down as `category=`.
    expect(tokenFromRaw('TYPE:Bug')).toMatchObject({ kind: 'type', value: 'bug', raw: 'type:bug', label: 'type:bug' });
    expect(tokenFromRaw('category:"Requirement change"')).toMatchObject({ kind: 'type', value: 'requirement_change' });
    expect(tokenFromRaw('type:requirement-change')?.value).toBe('requirement_change');
    expect(tokenFromRaw('type:""')).toBeUndefined();
    // HS2-PGFFR4: an unknown type is still a type chip; projects may define custom categories.
    expect(tokenFromRaw('type:NoSuch-Kind')).toMatchObject({
      kind: 'type',
      value: 'nosuch_kind',
      label: 'type:nosuch_kind',
    });
    expect(tokenQuery([tokenFromRaw('type:nosuch')!])).toEqual({ category: 'nosuch' });
    expect(consumeSearchToken('login type:feature ')).toMatchObject({
      text: 'login',
      token: { kind: 'type', value: 'feature' },
    });
    expect(tokenQuery(['type:bug', 'is:started', 'category:feature'].map((raw) => tokenFromRaw(raw)!))).toEqual({
      is: 'started',
      category: 'feature',
    });
  });

  it('adapts inline tokens to kerf SearchFieldToken keyed on raw', () => {
    const tag = { ...tokenFromRaw('tag:client')!, offset: 3 };
    expect(toTokenSearchToken(tag)).toEqual({
      value: 'tag:client',
      label: 'tag:client',
      offset: 3,
      accessibleLabel: 'tag client',
    });
    const has = tokenFromRaw('has:media-annotation')!;
    expect(toTokenSearchToken(has)).toMatchObject({
      value: 'has:media-annotation',
      label: 'has media annotation',
      accessibleLabel: 'has media annotation',
    });
  });
});

describe('group tokens (HS2-44W3TP)', () => {
  it('parses group: and has:group into chips with canonical raw text', () => {
    expect(tokenFromRaw('group:onboarding')).toEqual({
      kind: 'group',
      value: 'onboarding',
      raw: 'group:onboarding',
      label: 'group:onboarding',
    });
    expect(tokenFromRaw('GROUP:"Board drag & drop"')).toMatchObject({
      kind: 'group',
      value: 'Board drag & drop',
      raw: 'group:"Board drag & drop"',
    });
    expect(tokenFromRaw('group:"a \\"b\\" c"')).toMatchObject({ value: 'a "b" c', raw: 'group:"a \\"b\\" c"' });
    expect(tokenFromRaw('group:""')).toBeUndefined();
    expect(tokenFromRaw('has:group')).toEqual({ kind: 'has', value: 'group', raw: 'has:group', label: 'has group' });
  });

  it('consumes complete group tokens and leaves an unfinished quote as text', () => {
    expect(consumeSearchToken('parser group:"Search syntax" ')).toMatchObject({
      text: 'parser',
      token: { kind: 'group', value: 'Search syntax' },
    });
    expect(consumeSearchToken('parser group:"Search ').token).toBeUndefined();
    expect(consumeSearchTokens('NOT has:group AND group:x ', true).tokens.map((token) => token.raw)).toEqual([
      'has:group',
      'group:x',
    ]);
  });

  it('maps group tokens to the server query and keeps them out of plain text', () => {
    expect(tokenQuery([tokenFromRaw('group:"Board drag & drop"')!, tokenFromRaw('has:group')!])).toEqual({
      group: 'Board drag & drop',
      has_group: true,
    });
    expect(tokenQuery([tokenFromRaw('group:a')!, tokenFromRaw('group:b')!])).toEqual({ group: 'b' });
    expect(effectiveSearch('words group:x', []).text).toBe('words');
    expect(effectiveSearch('NOT has:group', []).text).toBe('NOT has:group');
    expect(toTokenSearchToken(tokenFromRaw('group:x')!).accessibleLabel).toBe('group x');
  });
});

describe('HS2-2GCMY1 one is: vocabulary', () => {
  it('turns every supported is: value into a chip and marks it as an advanced expression', () => {
    for (const value of SEARCH_LIFECYCLES) {
      expect(tokenFromRaw(`is:${value}`), value).toEqual({
        kind: 'is',
        value,
        raw: `is:${value}`,
        label: `is:${value}`,
      });
      expect(tokenFromRaw(`IS:${value.toUpperCase()}`)?.raw, value).toBe(`is:${value}`);
      expect(consumeSearchToken(`is:${value} `), value).toMatchObject({ text: '', token: { kind: 'is', value } });
      expect(usesAdvancedSearchExpression(`is:${value}`), value).toBe(true);
    }
    expect(consumeSearchToken('is:blocked ')).toMatchObject({ text: '', token: { kind: 'is', value: 'blocked' } });
    expect(tokenFromRaw('is:unknown')).toBeUndefined();
    expect(usesAdvancedSearchExpression('is:unknown')).toBe(false);
  });
  it('lists the same is: values as the server saved-view parser', () => {
    const rust = readFileSync(
        new URL('../../../crates/hotsheet-ticketing/src/saved_views.rs', import.meta.url),
        'utf8',
      ),
      list = /const LIFECYCLES: &\[&str\] = &\[([^\]]*)\];/.exec(rust)?.[1] ?? '';
    expect([...list.matchAll(/"([^"]+)"/g)].map((match) => match[1])).toEqual([...SEARCH_LIFECYCLES]);
  });
});

describe('milestone and due search terms (HS2-SV5CM3)', () => {
  it('parses milestone:, has:milestone, due: and is:overdue chips', () => {
    expect(tokenFromRaw('milestone:"1.0  Stable"')).toMatchObject({
      kind: 'milestone',
      value: '1.0  Stable',
      raw: 'milestone:"1.0  Stable"',
    });
    expect(tokenFromRaw('MILESTONE:01M8Z61P9Y')).toMatchObject({ kind: 'milestone', value: '01M8Z61P9Y' });
    expect(tokenFromRaw('milestone:""')).toBeUndefined();
    expect(tokenFromRaw('has:milestone')).toMatchObject({ kind: 'has', value: 'milestone' });
    expect(tokenFromRaw('IS:Overdue')).toMatchObject({ kind: 'overdue', raw: 'is:overdue' });
    expect(tokenFromRaw('due:<=2026-12-01')).toMatchObject({
      kind: 'due',
      value: '<=2026-12-01',
      bound: { op: '<=', date: '2026-12-01' },
    });
    expect(tokenFromRaw('due:>7D')).toMatchObject({ kind: 'due', value: '>7d', bound: { op: '>', days: 7 } });
    // Like the server's `due_term`: a comparison is required and the date must be real.
    expect(tokenFromRaw('due:2026-12-01')).toBeUndefined();
    expect(tokenFromRaw('due:<=2026-02-30')).toBeUndefined();
    expect(tokenFromRaw('due:<soon')).toBeUndefined();
    expect(consumeSearchToken('login due:>=2026-12-01 ')).toMatchObject({
      text: 'login',
      token: { kind: 'due', value: '>=2026-12-01' },
    });
    expect(consumeSearchTokens('milestone:"1.0 Stable" is:overdue', true).tokens.map((token) => token.kind)).toEqual([
      'milestone',
      'overdue',
    ]);
  });

  it('pushes milestone, has:milestone and inclusive due bounds to the index', () => {
    const tokens = [
      'milestone:beta',
      'milestone:"1.0 Stable"',
      'has:milestone',
      'due:<2026-12-01',
      'due:<=2026-12-05',
    ].map((raw) => tokenFromRaw(raw)!);
    expect(tokenQuery(tokens)).toEqual({
      milestone: '1.0 Stable',
      has_milestone: true,
      // `<2026-12-01` is on or before the day before; the earliest bound applies.
      due_before: '2026-11-30',
    });
    // Day counts and lower bounds need the local evaluator, so they send no index filter.
    expect(tokenQuery(['due:<=7d', 'due:>2026-12-01', 'is:overdue'].map((raw) => tokenFromRaw(raw)!))).toEqual({});
  });

  it('keeps due: and is:overdue chips in the evaluated search text', () => {
    const tokens = ['milestone:beta', 'due:<=7d', 'is:overdue'].map((raw) => tokenFromRaw(raw)!);
    expect(effectiveSearch('login', tokens).text).toBe('login due:<=7d is:overdue');
    expect(usesAdvancedSearchExpression('login due:<=7d')).toBe(true);
    expect(toTokenSearchToken(defined(tokens[0])).accessibleLabel).toBe('milestone beta');
  });
});

it('HS2-QZQQAD reads priority: as a stored-priority chip sent as the indexed filter', () => {
  expect(tokenFromRaw('priority:default')).toEqual({
    kind: 'priority',
    value: 'default',
    raw: 'priority:default',
    label: 'priority:default',
  });
  // Values compare ASCII case-insensitively and quote like `tag:`; `urgent` names `highest`.
  expect(tokenFromRaw('PRIORITY:"High"')?.raw).toBe('priority:high');
  expect(tokenFromRaw('priority:Urgent')).toMatchObject({ value: 'highest', raw: 'priority:highest' });
  for (const value of SEARCH_PRIORITIES) expect(searchPriority(value.toUpperCase())).toBe(value);
  // Any other value is plain text, like an unknown `is:` state.
  expect(tokenFromRaw('priority:soon')).toBeUndefined();
  expect(tokenFromRaw('priority:')).toBeUndefined();
  expect(searchPriority('lo')).toBeUndefined();
  expect(toTokenSearchToken(tokenFromRaw('priority:low')!).accessibleLabel).toBe('priority low');
  const parsed = consumeSearchTokens('login priority:default tag:ui ');
  expect(parsed.tokens.map((token) => token.kind)).toEqual(['priority', 'tag']);
  expect(parsed.text.trim()).toBe('login');
  expect(consumeSearchToken('triage priority:high ').token?.kind).toBe('priority');
  expect(consumeSearchTokens('priority:soon ').tokens).toEqual([]);
  // Without Boolean operators the chip is the index's `priority=` filter; the last chip is sent.
  expect(tokenQuery(parsed.tokens)).toEqual({ priority: 'default', tags: 'ui' });
  expect(tokenQuery(consumeSearchTokens('priority:high priority:low ').tokens)).toEqual({ priority: 'low' });
  expect(effectiveSearch(parsed.text, parsed.tokens).text).not.toContain('priority:');
  expect(usesAdvancedSearchExpression('priority:default')).toBe(false);
  expect(storeSearchText('login priority:default')).toBe('login priority:default');
});

it('HS2-F3WJ5Z reads created-by: as its own token, kept in the evaluated search text', () => {
  expect(tokenFromRaw('created-by:UX-Review')).toEqual({
    kind: 'created-by',
    value: 'UX-Review',
    raw: 'created-by:UX-Review',
    label: 'created-by:UX-Review',
  });
  expect(tokenFromRaw('Created-By:"design team"')?.raw).toBe('created-by:"design team"');
  expect(tokenFromRaw('created-by:')).toBeUndefined();
  expect(tokenFromRaw('created-by:"  "')).toBeUndefined();
  // The date terms that share the `created-` prefix still parse as dates.
  expect(tokenFromRaw('created-before:2026-09-01')?.kind).toBe('date');
  expect(toTokenSearchToken(tokenFromRaw('created-by:ai')!).accessibleLabel).toBe('created by ai');
  const parsed = consumeSearchTokens('tag:ux-review created-by:ux-review ');
  expect(parsed.tokens.map((token) => token.kind)).toEqual(['tag', 'created-by']);
  // Without Boolean operators the tag stays a structured filter and the creator term stays in the text.
  expect(effectiveSearch(parsed.text, parsed.tokens).text).toBe('created-by:ux-review');
  expect(effectiveSearch('', [...parsed.tokens].reverse()).text).toBe('created-by:ux-review');
  expect(consumeSearchToken('triage created-by:human ').token?.kind).toBe('created-by');
  // It has no index filter: the host evaluates the whole `expr`, or the rows are matched locally.
  expect(tokenQuery(parsed.tokens)).toEqual({ tags: 'ux-review' });
  expect(usesCreatorSearch('tag:ux-review created-by:ux-review')).toBe(true);
  expect(usesCreatorSearch('NOT (created-by:ai OR tag:x)')).toBe(true);
  expect(usesCreatorSearch('created-by:')).toBe(false);
  expect(usesCreatorSearch('created-before:2026-09-01')).toBe(false);
  expect(usesAdvancedSearchExpression('created-by:human')).toBe(true);
  expect(storeSearchText('login created-by:human')).toBeUndefined();
});

it('HS2-6E0H3X preserves exact branch spelling and branch conjunctions in the search expression', () => {
  const parsed = consumeSearchTokens('branch:Release/Stable tag:release ');
  expect(parsed.tokens.map((token) => token.raw)).toEqual(['branch:Release/Stable', 'tag:release']);
  expect(effectiveSearch(parsed.text, parsed.tokens).text).toBe('branch:Release/Stable tag:release');
  expect(usesRepositoryBranchSearch('NOT branch:"feature/next(2)"')).toBe(true);
  expect(usesRepositoryBranchSearch('branch:')).toBe(false);
});
