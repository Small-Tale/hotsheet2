import { describe, expect, it } from 'vitest';

import { createGuidanceSearchModel } from '../guidance-search-model';
import { defined } from '../test-defined';
import { GuidanceSettings } from './guidance-settings';

const emptyGuidanceSearch = createGuidanceSearchModel(() => undefined).state.value;

describe('GuidanceSettings rule summaries', () => {
  it('HS2-1YXCCW shows every reviewed immutable pin before batch registration', () => {
    const base = {
      loading: false,
      message: '',
      repository: 'https://example.test/one',
      sourceRef: 'main, v1.*',
      sourceId: 'one',
      ownerFilter: '',
      tagFilter: '',
      batchRows: [{ id: 'two', repository: 'https://example.test/two', refs: 'release' }],
    };
    const draft = String(GuidanceSettings(base));
    expect(draft).toContain('data-action="add-guidance-batch-row"');
    expect(draft).toContain('data-action="review-guidance-batch"');
    expect(draft).toContain('data-guidance-batch-row="0"');
    expect(draft).not.toContain('data-action="register-guidance-batch"');
    const reviewed = String(
      GuidanceSettings({
        ...base,
        batchReview: {
          requests: [
            { id: 'one', repository: base.repository, refs: ['main', 'v1.*'] },
            { id: 'two', repository: defined(base.batchRows[0]).repository, refs: ['release'] },
          ],
          pins: [
            {
              id: 'one-a',
              group_id: 'one',
              repository: base.repository,
              requested_ref: 'main',
              commit: 'a'.repeat(40),
              rules: 2,
              skills: 1,
            },
            {
              id: 'two',
              group_id: 'two',
              repository: defined(base.batchRows[0]).repository,
              requested_ref: 'release',
              commit: 'b'.repeat(40),
              rules: 1,
              skills: 0,
            },
          ],
        },
      }),
    );
    expect(reviewed).toContain('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
    expect(reviewed).toContain('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb');
    expect(reviewed).toContain('data-action="register-guidance-batch"');
  });
  it('HS2-63D6F9 shows a cached older choice and guards incompatible revisions', () => {
    const view = String(
      GuidanceSettings({
        loading: false,
        message: '',
        repository: '',
        sourceRef: '',
        sourceId: 'fixture',
        ownerFilter: '',
        tagFilter: '',
        olderCommitDrafts: { 'fixture/example': 'a'.repeat(40) },
        overview: {
          owner: 'builtin',
          explicit_selection: true,
          default_repository: '',
          sources: [
            {
              id: 'fixture',
              repository: 'https://example.test/rules',
              requested_ref: 'main',
              commit: 'b'.repeat(40),
              rules: [
                {
                  name: 'example',
                  description: 'Example rule',
                  version: 3,
                  pinned_sha256: 'c'.repeat(64),
                  chosen_version: 1,
                  chosen_sha256: 'd'.repeat(64),
                  chosen_commit: 'a'.repeat(40),
                  compatible: true,
                  minimum_hotsheet_version: null,
                  installed_version: 3,
                  owner: null,
                  tags: [],
                  selected: true,
                  historical_versions: [
                    {
                      version: 1,
                      sha256: 'd'.repeat(64),
                      commit: 'a'.repeat(40),
                      minimum_hotsheet_version: null,
                      compatible: true,
                    },
                    {
                      version: 2,
                      sha256: 'e'.repeat(64),
                      commit: 'f'.repeat(40),
                      minimum_hotsheet_version: '999.0.0',
                      compatible: false,
                    },
                  ],
                },
              ],
              skills: [],
            },
          ],
        },
      }),
    );
    expect(view).toContain('chosen v1');
    expect(view).toContain('Rule Version');
    expect(view).toContain('v1 · aaaaaaaaaaaa');
    expect(view).toContain('requires newer Hot Sheet');
    expect(view).toContain('data-action="cache-guidance-rule-version"');
    expect(view).toContain('Older Version Commit');
  });
  it('HS2-WEKNRD keeps recommendation states in a controlled dialog outside the form scroll', () => {
    const base = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: '',
      sourceId: '',
      ownerFilter: '',
      tagFilter: '',
    };
    const closed = String(GuidanceSettings(base));
    expect(closed).toContain('data-guidance-recommendations-dialog=""');
    expect(closed).toContain('data-controlled-open="false"');
    expect(closed.indexOf('data-guidance-recommendations-dialog')).toBeGreaterThan(
      closed.indexOf('id="guidance-content"'),
    );
    const loading = String(GuidanceSettings({ ...base, recommendationsOpen: true, recommendationsLoading: true }));
    expect(loading).toContain('data-controlled-open="true"');
    expect(loading).toContain('Checking local project signals…');
    const empty = String(GuidanceSettings({ ...base, recommendationsOpen: true }));
    expect(empty).toContain('Check recommendations to review suggestions');
    const failure = String(GuidanceSettings({ ...base, recommendationsOpen: true, recommendationsError: 'Offline.' }));
    expect(failure).toContain('Recommendation Status Unknown');
  });
  it('HS2-VSXE33 keeps the apply action in a separate footer with selection and busy state', () => {
    const base = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: '',
      sourceId: 'fixture',
      ownerFilter: '',
      tagFilter: '',
      overview: {
        owner: 'builtin' as const,
        explicit_selection: true,
        default_repository: '',
        sources: [
          {
            id: 'fixture',
            repository: 'https://example.test/rules',
            requested_ref: 'main',
            commit: 'a'.repeat(40),
            rules: [
              {
                name: 'rule',
                description: 'Rule',
                version: 1,
                installed_version: null,
                owner: null,
                tags: [],
                selected: true,
              },
            ],
            skills: [{ name: 'skill', selected: true }],
          },
        ],
      },
    };
    const ready = String(GuidanceSettings(base));
    const footer = ready.indexOf('aria-label="Guidance Actions"');
    expect(ready).toContain('2 rules and skills selected');
    expect(ready.indexOf('data-guidance-skill="skill"')).toBeLessThan(footer);
    expect(ready.indexOf('data-action="apply-guidance"')).toBeGreaterThan(footer);
    expect(ready.match(/<button[^>]*data-action="apply-guidance"[^>]*>/)?.[0]).not.toContain('disabled');
    expect(ready).toContain('Apply Selected Guidance');
    const busy = String(GuidanceSettings({ ...base, loading: true }));
    expect(busy).toContain('Applying Guidance…');
    expect(busy.match(/<button[^>]*data-action="apply-guidance"[^>]*>/)?.[0]).toContain('disabled');
  });
  it('HS2-019VVA groups long catalogs, preserves selections, and shows protected rule previews', () => {
    const rules = Array.from({ length: 36 }, (_, index) => ({
      name: `rule-${index}`,
      description: `Guidance rule ${index}`,
      version: 2,
      installed_version: index === 0 ? 1 : null,
      owner: index < 18 ? 'Hot Sheet' : 'Kerf',
      tags: index === 0 ? ['rust', 'testing'] : ['testing'],
      selected: index === 0,
    }));
    const base = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: '',
      sourceId: 'catalog',
      ownerFilter: '',
      tagFilter: '',
      overview: {
        owner: 'builtin' as const,
        explicit_selection: true,
        default_repository: '',
        sources: [
          {
            id: 'catalog',
            repository: 'https://example.test/rules',
            requested_ref: 'main',
            commit: 'a'.repeat(40),
            rules,
            skills: [],
          },
        ],
      },
    };
    const grouped = String(GuidanceSettings(base));
    expect(grouped).toContain('Hot Sheet · 18 rules');
    expect(grouped).toContain('Kerf · 18 rules');
    expect(grouped).toContain('1 selected');
    expect(grouped).toContain('0 selected');
    expect(grouped).toContain('rust');
    expect(grouped).toContain('data-guidance-rule="rule-0"');
    expect(grouped).toContain('data-action="preview-guidance-rule"');
    const filtered = String(GuidanceSettings({ ...base, ownerFilter: 'Hot Sheet', tagFilter: 'rust' }));
    expect(filtered).toContain('Hot Sheet · 1 rule');
    expect(filtered).not.toContain('Kerf · 18 rules');
    const preview = String(
      GuidanceSettings({
        ...base,
        rulePreview: {
          source: 'catalog',
          rule: 'rule-0',
          loading: false,
          error: '',
          result: {
            owner: 'builtin' as const,
            current: 'Local edit',
            pinned: 'Pinned v2',
            after: 'Local edit',
            outcome: 'protected' as const,
          },
        },
      }),
    );
    expect(preview).toContain('Local edits or a newer installed version are protected');
    expect(preview).toContain('Pinned Rule Offered');
    expect(preview).toContain('Pinned v2');
    expect(preview).toContain('Close Preview');
  });
  it('HS2-T0GHX5 starts setup with Instruction Writer without repeating the navigation title', () => {
    const markup = String(
      GuidanceSettings({
        loading: false,
        message: '',
        search: emptyGuidanceSearch,
        repository: '',
        sourceRef: '',
        sourceId: '',
        ownerFilter: '',
        tagFilter: '',
        overview: { owner: 'rulesync', explicit_selection: false, default_repository: '', sources: [] },
      }),
    );
    expect(markup).not.toContain('>Project guidance</');
    expect(markup).not.toContain('Choose a pinned rule source and the guidance this project receives.');
    expect(markup.indexOf('Instruction Writer')).toBeLessThan(markup.indexOf('Guidance Recommendations'));
    expect(markup.indexOf('Rulesync regenerates')).toBeLessThan(markup.indexOf('Guidance Recommendations'));
  });

  it('HS2-C9FC2K shows the pending Rulesync review action until a source is linked', () => {
    const props = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: '',
      sourceId: '',
      ownerFilter: '',
      tagFilter: '',
    };
    const overview = { owner: 'rulesync' as const, explicit_selection: false, default_repository: '', sources: [] };
    const pending = String(
      GuidanceSettings({ ...props, overview: { ...overview, pending_consolidation_review: true } }),
    );
    expect(pending).toContain('Rulesync Guidance Review Pending');
    expect(pending).toContain('Ticket sources');
    expect(pending).toContain('check-rulesync-updates');
    expect(
      String(GuidanceSettings({ ...props, overview: { ...overview, pending_consolidation_review: false } })),
    ).not.toContain('Rulesync Guidance Review Pending');
  });
  it('shows exact interview preview, consent, advisory answer, and unknown status (HS2-YGV9RN)', () => {
    const base = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: '',
      sourceId: '',
      ownerFilter: '',
      tagFilter: '',
    };
    const interview = {
      state: 'not_started' as const,
      preview: {
        fingerprint: 'review-1',
        context: {
          signals: ['react', 'vue'],
          candidates: [
            {
              id: 'candidate-1',
              source: 'source',
              kind: 'rule' as const,
              name: 'react-review',
              version: 1,
              pinned_commit: 'a'.repeat(40),
              selected: false,
              evidence: ['package.json: react'],
            },
          ],
        },
        questions: [{ id: 'active-framework', prompt: 'Which framework is active?', choices: ['react', 'vue'] }],
        outbound_prompt: 'Exact outbound JSON',
      },
      answer: null,
    };
    const preview = String(GuidanceSettings({ ...base, interview }));
    expect(preview).toContain('Exact outbound JSON');
    expect(preview).toContain('I Choose to Share This Context');
    expect(preview).not.toContain('Copy Prompt for AI');
    const awaiting = String(GuidanceSettings({ ...base, interview: { ...interview, state: 'awaiting_answer' } }));
    expect(awaiting).toContain('Copy Prompt for AI');
    expect(awaiting).toContain('AI Advisory JSON');
    const answered = String(
      GuidanceSettings({
        ...base,
        interview: {
          ...interview,
          state: 'answered',
          answer: { advice: [{ candidate_id: 'candidate-1', stance: 'uncertain', explanation: 'Ask a follow-up.' }] },
        },
      }),
    );
    expect(answered).toContain('Ask a follow-up.');
    expect(answered).not.toContain('Review Advisory Answer');
    expect(String(GuidanceSettings({ ...base, interviewError: 'Offline.' }))).toContain('Interview Status Unknown');
  });
  it('shows local recommendation changes and individual decision controls (HS2-QBXRFY)', () => {
    const base = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: '',
      sourceId: '',
      ownerFilter: '',
      tagFilter: '',
    };
    const recommendations = {
      fingerprint: 'scan',
      signals: [{ key: 'rust', evidence: 'Cargo.toml' }],
      candidates: [
        {
          source: 'rules',
          kind: 'rule' as const,
          name: 'rust-lint',
          version: 2,
          description: 'Rust lint and formatting',
          pinned_commit: 'abcdef1234567890',
          evidence: ['Cargo.toml'],
          fingerprint: 'candidate',
          selected: false,
          installed_version: null,
          state: 'new' as const,
        },
      ],
      changes: [{ source: 'rules', kind: 'rule' as const, name: 'rust-lint', change: 'new' as const }],
      source_registration_suggested: false,
      first_accept_replaces_bundled_default: true,
    };
    const markup = String(GuidanceSettings({ ...base, recommendations }));
    expect(markup).toContain('New Guidance Recommendations Are Available');
    expect(markup).toContain('Rust lint and formatting');
    expect(markup).toContain('Evidence: Cargo.toml');
    expect(markup).toContain('data-recommendation-fingerprint="candidate"');
    expect(markup).toContain('Accept Selection');
    expect(markup).toContain('Dismiss');
    expect(markup).toContain('first accepted selection replaces the bundled default');
    const dismissed = String(
      GuidanceSettings({
        ...base,
        recommendations: {
          ...recommendations,
          changes: [],
          candidates: [{ ...defined(recommendations.candidates[0]), state: 'dismissed' as const }],
        },
      }),
    );
    expect(dismissed).not.toContain('New Guidance Recommendations Are Available');
    expect(dismissed).toContain('dismissed');
    const offline = String(GuidanceSettings({ ...base, recommendationsError: 'Local scan unavailable.' }));
    expect(offline).toContain('Recommendation Status Unknown');
    expect(offline).not.toContain('No guidance suggestions match');
  });
  it('separates changed upstream revisions, pending pinned installation, and failed checks', () => {
    const base = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: 'main',
      sourceId: 'fixture',
      ownerFilter: '',
      tagFilter: '',
      overview: {
        owner: 'builtin' as const,
        explicit_selection: true,
        default_repository: '',
        sources: [
          {
            id: 'fixture',
            repository: 'https://example.test/source.git',
            requested_ref: 'main',
            commit: '1111111111111111111111111111111111111111',
            rules: [
              {
                name: 'example',
                description: 'Example rule',
                version: 2,
                installed_version: 1,
                owner: null,
                tags: [],
                selected: true,
              },
            ],
            skills: [],
          },
        ],
      },
    };
    const update = {
      id: 'fixture',
      requested_ref: 'main',
      pinned_commit: defined(base.overview.sources[0]).commit,
      observed_commit: '2222222222222222222222222222222222222222',
      state: 'revision_changed' as const,
      other_refs: [{ reference: 'refs/tags/v2', commit: '3333333333333333333333333333333333333333' }],
      other_refs_truncated: false,
    };
    const changed = String(
      GuidanceSettings({
        ...base,
        updates: [update],
        review: {
          update,
          changes: [
            { name: 'example', kind: 'rule', change: 'updated', selected: true, before_version: 2, after_version: 3 },
          ],
        },
      }),
    );
    expect(changed).toContain('fixture Has A Different Source Revision');
    expect(changed).toContain('Review fixture');
    expect(changed).toContain('refs/tags/v2');
    expect(changed).toContain('rule example: updated v2 → v3');
    expect(changed).toContain('1 selected rule(s) still need Apply Selected Guidance');
    const failed = String(
      GuidanceSettings({
        ...base,
        updates: [{ ...update, state: 'check_failed' }],
        updatesError: 'Remote check failed.',
      }),
    );
    expect(failed).toContain('Source Check Failed');
    expect(failed).toContain('Previous results may be stale');
    expect(failed).not.toContain('Refresh Reviewed Pin');
    const current = String(GuidanceSettings({ ...base, updates: [{ ...update, state: 'current' }] }));
    expect(current).toContain('source is current');
    expect(current).toContain('selected rule(s) still need Apply Selected Guidance');
    const removed = String(
      GuidanceSettings({
        ...base,
        review: {
          update,
          changes: [
            {
              name: 'example',
              kind: 'rule',
              change: 'removed',
              selected: true,
              before_version: 2,
              after_version: null,
            },
          ],
        },
      }),
    );
    expect(removed).toContain('Deselect and apply those entries at the old pin');
    expect(removed).toMatch(
      /data-action="refresh-reviewed-guidance"[^>]*disabled|disabled[^>]*data-action="refresh-reviewed-guidance"/,
    );
  });
  it('shows standalone Rulesync lock freshness and keeps the executable version separate', () => {
    const base = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: '',
      sourceId: '',
      ownerFilter: '',
      tagFilter: '',
    };
    for (const state of ['current', 'outdated', 'unlocked', 'unknown'] as const) {
      const markup = String(
        GuidanceSettings({
          ...base,
          rulesyncUpdateReport: {
            state,
            executable_version: '38.0.0',
            sources: [{ source: 'fixture', state, requested_ref: 'main', locked_ref: 'first', latest_ref: 'second' }],
          },
        }),
      );
      expect(markup).toContain('data-rulesync-update-status');
      expect(markup).toContain('Rulesync 38.0.0');
      expect(markup).toContain(`fixture: ${state}`);
      expect(markup).toContain('locked first');
    }
    expect(String(GuidanceSettings(base))).not.toContain('data-rulesync-update-status');
  });
  it('shows only blocked newer bundled sections as a review notice', () => {
    const props = {
      loading: false,
      message: '',
      search: emptyGuidanceSearch,
      repository: '',
      sourceRef: '',
      sourceId: '',
      ownerFilter: '',
      tagFilter: '',
    };
    expect(String(GuidanceSettings(props))).not.toContain('Bundled Guidance Needs Review');
    const markup = String(
      GuidanceSettings({
        ...props,
        bundledGuidanceBlocked: [
          { path: 'AGENTS.md', section: 'ticket-driven-work', installedVersion: 1, bundledVersion: 6 },
        ],
      }),
    );
    expect(markup).toContain('Bundled Guidance Needs Review');
    expect(markup).toContain('AGENTS.md: ticket-driven-work (local v1, bundled v6)');
    expect(markup).toContain('Hot Sheet preserved the local text');
  });
  it('leads with the human description and keeps the slug with the available version', () => {
    const markup = String(
      GuidanceSettings({
        loading: false,
        message: '',
        search: emptyGuidanceSearch,
        repository: '',
        sourceRef: '',
        sourceId: '',
        ownerFilter: '',
        tagFilter: '',
        overview: {
          owner: 'builtin',
          explicit_selection: true,
          default_repository: '',
          sources: [
            {
              id: 'rules',
              repository: 'https://example.test/rules',
              requested_ref: 'v1',
              commit: '1234567890abcdef',
              rules: [
                {
                  name: 'rust-lint-and-format',
                  description: 'Rust lint and formatting defaults',
                  version: 4,
                  installed_version: 3,
                  owner: 'rust',
                  tags: ['rust'],
                  selected: true,
                },
                {
                  name: 'hotsheet-visual-qa',
                  description: 'Visual review of rendered changes',
                  version: 2,
                  installed_version: null,
                  owner: 'hotsheet',
                  tags: ['testing'],
                  selected: false,
                },
              ],
              skills: [],
            },
          ],
        },
      }),
    );
    expect(markup).toMatch(/class="kui-checkbox__label"[^>]*>Rust lint and formatting defaults/);
    expect(markup).toContain('rust-lint-and-format · available v4 · v3 installed');
    expect(markup).toContain('hotsheet-visual-qa · available v2 · not installed');
  });
});

describe('GuidanceSettings bundled sections (HS2-0CE1A1)', () => {
  const base = {
    loading: false,
    message: '',
    search: emptyGuidanceSearch,
    repository: '',
    sourceRef: '',
    sourceId: '',
    ownerFilter: '',
    tagFilter: '',
  };
  const overview = {
    owner: 'builtin' as const,
    explicit_selection: false,
    default_repository: '',
    sources: [],
    bundled_sections: [
      { name: 'ticket-driven-work', version: 9, enabled: true },
      { name: 'visual-qa', version: 3, enabled: false },
      { name: 'future-rule', version: 1, enabled: true },
    ],
  };

  it('lists each bundled section as a checkbox with its state and counts them in the footer', () => {
    const markup = String(GuidanceSettings({ ...base, overview }));
    expect(markup).toContain('Bundled Hot Sheet guidance');
    const row = (name: string) => {
      const start = markup.indexOf(`data-guidance-section="${name}"`);
      return markup.slice(start, markup.indexOf('</section>', start));
    };
    expect(row('ticket-driven-work')).toContain('Ticket-driven work');
    expect(row('ticket-driven-work')).toContain('ticket-driven-work · v9');
    expect(row('ticket-driven-work')).toContain('data-action="toggle-guidance-section"');
    expect(row('ticket-driven-work')).toMatch(/checked/);
    expect(row('visual-qa')).toContain('Visual QA');
    expect(row('visual-qa')).not.toMatch(/\schecked(=|\s|>)/);
    expect(row('future-rule')).toContain('Future rule');
    // With no registered source the footer still offers Apply and counts the sections on.
    expect(markup).toContain('2 of 3 bundled sections on');
    expect(markup).toContain('data-action="apply-guidance"');
  });

  it('disables the checkboxes while guidance is busy and hides the list for an older server', () => {
    expect(String(GuidanceSettings({ ...base, overview, loading: true }))).toMatch(
      /data-guidance-section="visual-qa"[\s\S]*?disabled/,
    );
    const older = String(GuidanceSettings({ ...base, overview: { ...overview, bundled_sections: undefined } }));
    expect(older).not.toContain('data-guidance-bundled-sections');
    expect(older).not.toContain('data-action="apply-guidance"');
  });
});
