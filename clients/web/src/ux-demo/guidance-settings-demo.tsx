import { CatalogExample } from '@kerfjs/ui/catalog';

import type {
  GuidanceInterviewReview,
  GuidanceOverview,
  GuidanceRecommendationReport,
  SettingProvenance,
} from '../api';
import { GuidanceSettings } from '../components/guidance-settings';
import { SettingScopeControl } from '../components/setting-scope-control';
import { REFRESH_ON_OPEN_KEY, type RefreshOnOpen, refreshOnOpenMode } from '../setting-scopes';
import type { DemoModule } from './demo-module';

/** HS2-K99RB5: Update AI Tool Files on Open from the built-in, the app setting, or this project's override. */
function refreshOnOpenDemo(layers: { global?: RefreshOnOpen; local?: RefreshOnOpen }, disabled = false) {
  const source = layers.local ? 'local' : layers.global ? 'global' : null;
  const provenance: SettingProvenance = {
    key: REFRESH_ON_OPEN_KEY,
    scopes: ['global', 'local'],
    default_scope: 'global',
    effective: source ? layers[source] : null,
    source,
    layers: { global: layers.global ?? null, shared: null, local: layers.local ?? null },
    built_in: 'automatic',
  };
  return {
    value: refreshOnOpenMode(provenance),
    disabled,
    scope: (
      <SettingScopeControl
        label="Update AI Tool Files on Open"
        machine="studio-mac"
        provenance={provenance}
        disabled={disabled}
      />
    ),
  };
}

export function GuidanceSettingsDemo() {
  const interview: GuidanceInterviewReview = {
    state: 'not_started',
    preview: {
      fingerprint: 'interview-demo-v1',
      context: {
        signals: ['react', 'vue'],
        candidates: [
          {
            id: 'candidate-1',
            source: 'playbook',
            kind: 'rule',
            name: 'react-review',
            version: 1,
            pinned_commit: '1111111111111111111111111111111111111111',
            selected: false,
            evidence: ['package.json: react'],
          },
        ],
      },
      questions: [
        {
          id: 'active-framework',
          prompt: 'Which detected UI frameworks are actively used?',
          choices: ['react', 'vue'],
        },
      ],
      outbound_prompt:
        'Use only this context: {"signals":["react","vue"],"candidates":["candidate-1"]}. Return advisory JSON only.',
    },
    answer: null,
  };
  const recommendations: GuidanceRecommendationReport = {
    fingerprint: 'demo-signals-a',
    signals: [{ key: 'manifest', evidence: 'Cargo.toml' }],
    candidates: [
      {
        source: 'playbook',
        kind: 'rule',
        name: 'rust-lint',
        version: 2,
        description: 'Use the Rust lint and formatting defaults.',
        pinned_commit: '1111111111111111111111111111111111111111',
        evidence: ['Cargo.toml', 'Rust rule tags'],
        fingerprint: 'rust-lint-v2',
        selected: false,
        installed_version: 1,
        state: 'new',
      },
      {
        source: 'playbook',
        kind: 'skill',
        name: 'rust-review',
        version: 1,
        description: 'Review Rust changes with the pinned project skill.',
        pinned_commit: '1111111111111111111111111111111111111111',
        evidence: ['Cargo.toml', 'Rust skill name'],
        fingerprint: 'rust-review-v1',
        selected: false,
        installed_version: null,
        state: 'dismissed',
      },
    ],
    changes: [
      { source: 'playbook', kind: 'rule', name: 'rust-lint', change: 'changed' },
      { source: 'playbook', kind: 'rule', name: 'old-rust-rule', change: 'withdrawn' },
    ],
    source_registration_suggested: false,
    first_accept_replaces_bundled_default: false,
  };
  const pinnedCommit = '1111111111111111111111111111111111111111';
  const updateOverview: GuidanceOverview = {
    owner: 'builtin',
    explicit_selection: true,
    default_repository: '',
    sources: [
      {
        id: 'playbook',
        repository: 'https://example.test/playbook.git',
        requested_ref: 'main',
        commit: pinnedCommit,
        rules: [
          {
            name: 'example',
            description: 'Example rule',
            version: 1,
            installed_version: 1,
            owner: null,
            tags: [],
            selected: true,
          },
        ],
        skills: [{ name: 'example-skill', selected: true }],
      },
    ],
  };
  const update = {
    id: 'playbook',
    requested_ref: 'main',
    pinned_commit: pinnedCommit,
    observed_commit: '2222222222222222222222222222222222222222',
    state: 'revision_changed' as const,
    other_refs: [{ reference: 'refs/tags/v2', commit: '3333333333333333333333333333333333333333' }],
    other_refs_truncated: false,
  };
  const plain = {
    loading: false,
    message: '',
    query: '',
    repository: '',
    sourceRef: 'main',
    sourceId: 'playbook',
    ownerFilter: '',
    tagFilter: '',
    overview: updateOverview,
  };
  return (
    <>
      <CatalogExample label="Update AI Tool Files on Open: Built-in Automatically">
        <GuidanceSettings {...plain} refreshOnOpen={refreshOnOpenDemo({})} />
      </CatalogExample>
      <CatalogExample label="Update AI Tool Files on Open: Ask First for All Projects">
        <GuidanceSettings {...plain} refreshOnOpen={refreshOnOpenDemo({ global: 'ask' })} />
      </CatalogExample>
      <CatalogExample label="Update AI Tool Files on Open: Never for This Project">
        <GuidanceSettings {...plain} refreshOnOpen={refreshOnOpenDemo({ global: 'ask', local: 'off' })} />
      </CatalogExample>
      <CatalogExample label="Update AI Tool Files on Open: Saving">
        <GuidanceSettings {...plain} refreshOnOpen={refreshOnOpenDemo({ local: 'ask' }, true)} />
      </CatalogExample>
      <CatalogExample label="Guidance Interview: Preview and Consent">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          interview={interview}
        />
      </CatalogExample>
      <CatalogExample label="Guidance Interview: Awaiting Answer">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          interview={{ ...interview, state: 'awaiting_answer' }}
          interviewAnswerDraft='{"advice":[{"candidate_id":"candidate-1","stance":"uncertain","explanation":"Ask which framework runs in production."}]}'
        />
      </CatalogExample>
      <CatalogExample label="Guidance Interview: Advisory Answer">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          interview={{
            ...interview,
            state: 'answered',
            answer: {
              advice: [
                {
                  candidate_id: 'candidate-1',
                  stance: 'uncertain',
                  explanation: 'Ask which framework runs in production.',
                },
              ],
            },
          }}
        />
      </CatalogExample>
      <CatalogExample label="Guidance Interview: Offline or Unknown">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          interviewError="Local interview status is unavailable."
        />
      </CatalogExample>
      <CatalogExample label="Recommendations: Changed, Dismissed, and Withdrawn">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          recommendations={recommendations}
        />
      </CatalogExample>
      <CatalogExample label="Recommendations: Selected and Reviewed">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          recommendations={{
            ...recommendations,
            changes: [],
            candidates: recommendations.candidates
              .slice(0, 1)
              .map((candidate) => ({ ...candidate, selected: true, state: 'accepted' })),
          }}
        />
      </CatalogExample>
      <CatalogExample label="Recommendations: No Source and First Selection">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          recommendations={{
            ...recommendations,
            candidates: [],
            changes: [],
            source_registration_suggested: true,
            first_accept_replaces_bundled_default: true,
          }}
        />
      </CatalogExample>
      <CatalogExample label="Recommendations: Checking and Unknown">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          recommendations={recommendations}
          recommendationsLoading
          recommendationsError="Local project evidence is unavailable."
        />
      </CatalogExample>
      <CatalogExample label="Description-First Rules with Installation Status">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository="https://github.com/Small-Tale/ai-playbook.git"
          sourceRef="v1.2.0"
          sourceId="ai-playbook"
          ownerFilter=""
          tagFilter=""
          overview={{
            owner: 'builtin',
            explicit_selection: true,
            default_repository: 'https://github.com/Small-Tale/ai-playbook.git',
            sources: [
              {
                id: 'ai-playbook',
                repository: 'https://github.com/Small-Tale/ai-playbook.git',
                requested_ref: 'v1.2.0',
                commit: '7cb9499a655a15213666d684a6659db43f840acf',
                rules: [
                  {
                    name: 'rust-lint-and-format',
                    version: 1,
                    installed_version: null,
                    description: 'Rust lint and formatting defaults',
                    owner: 'rust',
                    tags: ['rust', 'lint'],
                    selected: false,
                  },
                  {
                    name: 'hotsheet-visual-qa',
                    version: 2,
                    installed_version: 1,
                    description: 'Visual review of rendered changes',
                    owner: 'hotsheet',
                    tags: ['ui', 'testing'],
                    selected: true,
                  },
                ],
                skills: [{ name: 'example-skill', selected: false }],
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample label="Source Revision Available and Reviewed">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          updates={[update]}
          review={{
            update,
            changes: [
              { name: 'example', kind: 'rule', change: 'updated', selected: true, before_version: 1, after_version: 2 },
              {
                name: 'new-rule',
                kind: 'rule',
                change: 'added',
                selected: false,
                before_version: null,
                after_version: 1,
              },
              {
                name: 'example-skill',
                kind: 'skill',
                change: 'updated',
                selected: true,
                before_version: null,
                after_version: null,
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample label="Current Source">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          updates={[{ ...update, observed_commit: update.pinned_commit, state: 'current' }]}
        />
      </CatalogExample>
      <CatalogExample label="Stale Source Check">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          updates={[update]}
          updatesCheckedAt={Date.UTC(2026, 9, 21, 12)}
          updatesError="Source could not be checked."
        />
      </CatalogExample>
      <CatalogExample label="Unregistered">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="ai-playbook"
          ownerFilter=""
          tagFilter=""
        />
      </CatalogExample>
      <CatalogExample label="Bundled Sections with One Turned Off">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="ai-playbook"
          ownerFilter=""
          tagFilter=""
          overview={{
            owner: 'builtin',
            explicit_selection: false,
            default_repository: '',
            sources: [],
            bundled_sections: [
              { name: 'ticket-driven-work', version: 9, enabled: true },
              { name: 'testing-philosophy', version: 8, enabled: true },
              { name: 'requirements-documentation', version: 4, enabled: true },
              { name: 'visual-qa', version: 2, enabled: false },
              { name: 'sandbox-recovery', version: 2, enabled: true },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample label="Bundled Guidance Needs Review">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="ai-playbook"
          ownerFilter=""
          tagFilter=""
          bundledGuidanceBlocked={[
            { path: 'AGENTS.md', section: 'ticket-driven-work', installedVersion: 1, bundledVersion: 6 },
          ]}
        />
      </CatalogExample>
      {(['current', 'outdated', 'unlocked', 'unknown'] as const).map((state) => (
        <CatalogExample label={`Standalone Rulesync ${state}`}>
          <GuidanceSettings
            loading={false}
            message=""
            query=""
            repository=""
            sourceRef="main"
            sourceId="ai-playbook"
            ownerFilter=""
            tagFilter=""
            rulesyncUpdateReport={{
              state,
              executable_version: '38.0.0',
              sources: [
                {
                  source: 'https://github.com/Small-Tale/ai-playbook.git',
                  state,
                  requested_ref: 'main',
                  locked_ref: state === 'unlocked' ? null : 'fcb8556bef14a9dfdaf8cc53f8b36dfb13d9a36a',
                  latest_ref: state === 'unknown' ? null : '7cb9499a655a15213666d684a6659db43f840acf',
                },
              ],
              ...(state === 'unknown' ? { reason: 'Source ref could not be resolved' } : {}),
            }}
          />
        </CatalogExample>
      ))}
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'guidance-settings': { catalogExamples: true, Demo: GuidanceSettingsDemo },
  },
};
