import { describe, expect, it } from 'vitest';

import { CodexInstructionBudgetBanner } from './codex-instruction-budget-banner';

describe('CodexInstructionBudgetBanner (HS2-XQPB6Q)', () => {
  it('names the user value, its file and the bytes the instructions need, with a dismiss action', () => {
    const markup = String(
      CodexInstructionBudgetBanner({ notice: { path: '.codex/config.toml', value: 40000, needed: 59768 } }),
    );
    expect(markup).toContain('Codex Cuts Off Project Instructions');
    expect(markup).toContain('at most 40,000 bytes');
    expect(markup).toContain('project_doc_max_bytes in .codex/config.toml');
    expect(markup).toContain('need 59,768 bytes');
    expect(markup).toContain('remove it so Hot Sheet manages it');
    expect(markup).toContain('data-action="dismiss-codex-instruction-budget-notice"');
    expect(markup).toContain('data-component="state-banner"');
    expect(markup).toContain('data-component="codex-instruction-budget-banner"');
  });
});
