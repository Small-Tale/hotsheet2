import { describe, expect, it } from 'vitest';

import { aiCreatorLabel, creatorMatches, isAiInitiatedCreator, ticketCreationTitle } from './ticket-creator';

describe('creatorMatches (HS2-F3WJ5Z)', () => {
  it('names a creator by id or role, ASCII case-insensitively, and never an unknown creator', () => {
    const intake = { role: 'human', id: 'UX-Review' } as const;
    expect(creatorMatches(intake, 'ux-review')).toBe(true);
    expect(creatorMatches(intake, ' HUMAN ')).toBe(true);
    expect(creatorMatches(intake, 'ai')).toBe(false);
    expect(creatorMatches(intake, 'ux')).toBe(false);
    expect(creatorMatches(intake, '')).toBe(false);
    expect(creatorMatches({ role: 'system' }, 'system')).toBe(true);
    expect(creatorMatches(undefined, 'human')).toBe(false);
  });
});

describe('aiCreatorLabel (HS2-9FPHWY)', () => {
  it('marks only an AI creator, naming a known tool', () => {
    expect(aiCreatorLabel({ role: 'ai' })).toBe('Created by AI');
    expect(aiCreatorLabel({ role: 'ai', id: 'claude-01ABC' })).toBe('Created by AI (Claude)');
    expect(aiCreatorLabel({ role: 'ai', id: 'codex' })).toBe('Created by AI (Codex)');
    expect(aiCreatorLabel({ role: 'ai', id: 'opaque-session-token' })).toBe('Created by AI');
  });

  it('keeps people, Hot Sheet, and unknown creators prominent', () => {
    expect(aiCreatorLabel(undefined)).toBeUndefined();
    expect(aiCreatorLabel({ role: 'human' })).toBeUndefined();
    expect(aiCreatorLabel({ role: 'human', id: 'claude' })).toBeUndefined();
    expect(aiCreatorLabel({ role: 'system', id: 'hotsheet' })).toBeUndefined();
    expect(aiCreatorLabel({ role: 'unknown' })).toBeUndefined();
  });
});

describe('AI-for-human creators (HS2-BZQ5V6)', () => {
  it("renders a ticket an AI created for a person like a person's ticket", () => {
    expect(aiCreatorLabel({ role: 'ai', id: 'claude-01ABC', on_behalf_of: 'human' })).toBeUndefined();
    expect(aiCreatorLabel({ role: 'ai', on_behalf_of: 'human' })).toBeUndefined();
    expect(isAiInitiatedCreator({ role: 'ai', on_behalf_of: 'human' })).toBe(false);
    expect(isAiInitiatedCreator({ role: 'ai' })).toBe(true);
    expect(isAiInitiatedCreator({ role: 'human' })).toBe(false);
    expect(isAiInitiatedCreator(undefined)).toBe(false);
  });

  it('keeps the authorship honest where creation is shown as text', () => {
    expect(ticketCreationTitle({ role: 'ai', id: 'codex-7', on_behalf_of: 'human' })).toBe(
      'Created by AI (Codex) for you',
    );
    expect(ticketCreationTitle({ role: 'ai', id: 'opaque', on_behalf_of: 'human' })).toBe('Created by AI for you');
    expect(ticketCreationTitle({ role: 'ai', id: 'claude' })).toBe('Ticket created');
    expect(ticketCreationTitle({ role: 'human' })).toBe('Ticket created');
    expect(ticketCreationTitle(undefined)).toBe('Ticket created');
  });
});
