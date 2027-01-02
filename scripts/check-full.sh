#!/bin/bash
# HS2-RS0FFT: complete package-stage catalog for the affected gate.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all --check
# HS2-PQVRR1: validate coverage evidence before a long affected suite can fail or exhaust CI First's budget.
zsh -ic 'node scripts/check-test-coverage.mjs'
# HS2-140YMZ: route inventory must reach the versioned contract before broad suites start.
(
  cd clients/web
  zsh -ic 'node scripts/check-openapi-routes.mjs'
)
cargo lint
zsh -ic 'node scripts/windows-cfg-check.mjs'
cargo nextest run --all-features --status-level leak
zsh -ic 'node --test scripts/instruction-policy.test.mjs scripts/sync-ai-playbook.test.mjs scripts/check-test-coverage.test.mjs scripts/check-test-quarantine.test.mjs scripts/gitgist-tooling.test.mjs scripts/check-rulesync-generation.test.mjs scripts/repository-env-isolation.test.mjs scripts/windows-line-endings.test.mjs'
zsh -ic 'node --test --import ./scripts/root-test-reads-preload.mjs scripts/test-quiet.test.mjs scripts/test-profile.test.mjs scripts/gate-timings.test.mjs scripts/gate-review.test.mjs scripts/playwright-retries.test.mjs scripts/ci-gate.test.mjs scripts/ci-cadence.test.mjs scripts/ci-completion-proposal.test.mjs scripts/verified-worktree-cleanup.test.mjs scripts/ci-failure-parse.test.mjs scripts/ci-failure-attribution.test.mjs scripts/failing-test-coverage.test.mjs scripts/integration-record.test.mjs scripts/gate-plan.test.mjs scripts/gate-edge-plan.test.mjs scripts/gate-budget.test.mjs scripts/gate-test-plan.test.mjs scripts/gate-case-rerun.test.mjs scripts/gate-ticket-profile.test.mjs scripts/local-gate.test.mjs scripts/stage-lifetime.test.mjs scripts/job-progress.test.mjs scripts/installed-dependencies.test.mjs scripts/git-hooks.test.mjs scripts/windows-crt-directives.test.mjs scripts/windows-crt-link-correlation.test.mjs scripts/throughput-baseline.test.mjs scripts/main-integration-options.test.mjs scripts/main-integration-authority.test.mjs scripts/main-integration-window.test.mjs scripts/integration-batch.test.mjs scripts/macos-dev-signing.test.mjs scripts/platform-failure-report.test.mjs scripts/platform-matrix.test.mjs scripts/browser-engines.test.mjs scripts/root-test-reads.test.mjs scripts/rust-workspace-policies.test.mjs scripts/windows-cfg-check.test.mjs scripts/script-test-temp-cleanup.test.mjs scripts/release.test.mjs scripts/release-version.test.mjs scripts/release-notes.test.mjs scripts/release-platform-gate.test.mjs scripts/release-artifact-manifest.test.mjs scripts/release-native.test.mjs scripts/release-artifacts.test.mjs scripts/release-licenses.test.mjs scripts/release-assemble.test.mjs scripts/release-notarize.test.mjs scripts/release-workflow.test.mjs scripts/ai-cli-matrix.test.mjs'
zsh -ic 'node --test scripts/verify-playwright-shards.test.mjs'
zsh -ic 'node scripts/check-test-quarantine.mjs'
zsh -ic 'node scripts/sync-role-skills.mjs --check'
(
  cd clients/web
  zsh -ic 'npm run format:sources:check && npm run lint:web && npm run typecheck && npm run test:unit && npm run build'
)
(
  cd migrator
  zsh -ic 'npm run lint && npm run test:coverage'
)
(
  cd spikes/kerf-webawesome
  zsh -ic 'npm run lint && npm run typecheck && npm run build'
)
