import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { expect, it } from 'vitest';

import { HaltedSessionPopup } from './halted-session-popup';

it('composes an accessible permission-style halt card with the production actions', () => {
  const markup = String(
    HaltedSessionPopup({
      episode: {
        key: 'episode',
        kind: 'terminal',
        projectId: 'p',
        projectName: '<Project>',
        sessionId: 't',
        sessionName: 'Claude',
        message: '<script>bad</script>',
      },
    }),
  );
  expect(markup).toContain('popover="manual"');
  expect(markup).toContain('data-top-layer-overlay');
  expect(markup).toContain('aria-label="AI session halted"');
  expect(markup).toMatch(/<article class="notification-card" data-elevation="popup-contained"/);
  expect(markup).toContain('class="notification-card__details" data-appearance="code"');
  expect(markup).toContain('halted-session-popup__primary');
  expect(markup).toContain('data-action="open-halted-session"');
  expect(markup).toContain('data-action="dismiss-halted-session"');
  expect(markup).toContain('data-action="pause-notifications"');
  expect(markup).not.toContain('<script>');
});

it('labels each question above Kerf-owned choices, never as a legend on an app frame (HS2-VYE8TW)', () => {
  const long = 'When the status pills wrap at a narrow sidebar width, which pill should come first in the row?',
    markup = String(
      HaltedSessionPopup({
        episode: {
          key: 'question',
          kind: 'question',
          projectId: 'p',
          projectName: 'Project',
          sessionId: 't',
          sessionName: 'Claude',
          message: long,
          question: {
            question: long,
            tool_use_id: 'tool',
            at: '2026-01-01T00:00:00Z',
            questions: [
              { question: long, options: [{ label: 'Needs you first', description: 'The actionable pill leads.' }] },
              { question: 'Which checks?', options: [{ label: 'Unit' }, { label: 'Browser' }], multiSelect: true },
              { question: 'Any details?' },
            ],
          },
        },
      }),
    ),
    questions = markup.split('<div class="halted-session-popup__question">').slice(1);
  expect(questions).toHaveLength(3);
  // The app no longer draws a bordered fieldset whose legend straddles its border.
  expect(markup).not.toContain('<fieldset class="halted-session-popup__question"');
  const [single = '', multi = '', free = ''] = questions;
  expect(single).toContain('data-component="radio-group"');
  // The question is readable prose above the choices that names the group, not a Kerf field label.
  expect(single.indexOf(long)).toBeLessThan(single.indexOf('data-component="radio-group"'));
  expect(single).toMatch(/data-component="radio-group"[^>]*aria-label="When the status pills/);
  expect(single).not.toContain('kui-radio-group__label');
  expect(single).toContain('The actionable pill leads.');
  expect([...single.matchAll(/<input[^>]*type="radio"[^>]*>/g)].map(([input]) => input)).toEqual([
    expect.stringMatching(/name="choice-0"[^>]*value="0"|value="0"[^>]*name="choice-0"/),
    expect.stringMatching(/name="choice-0"[^>]*value="other"|value="other"[^>]*name="choice-0"/),
  ]);
  expect(single.match(/<input[^>]*name="other-0"[^>]*>/)?.[0]).toContain(`aria-label="Other Answer for ${long}"`);
  expect(multi).toContain('data-component="checkbox-group"');
  expect(multi).toContain('id="halted-session-question-1"');
  expect(multi).toContain('aria-labelledby="halted-session-question-1"');
  expect([...multi.matchAll(/<input[^>]*type="checkbox"[^>]*name="choice-1"/g)]).toHaveLength(3);
  // A question without options names its answer field.
  expect(free).toContain('data-component="text-field"');
  expect(free).toMatch(/<strong[^>]*>Any details\?<\/strong>/);
  expect(free.match(/<input[^>]*name="other-2"[^>]*>/)?.[0]).toContain('aria-label="Any details?"');
  expect(free).toMatch(/<input[^>]*name="other-2"/);
  expect(free).toContain('maxlength="2000"');
  expect(free).not.toContain('name="choice-2"');
});

it('paints the prompt shadow on the scrolling dialog, never on the card it clips (HS2-D6T8EH)', () => {
  for (const kind of ['terminal', 'question'] as const) {
    const markup = String(
      HaltedSessionPopup({
        episode: { key: kind, kind, projectId: 'p', projectName: 'P', sessionId: 't', sessionName: 'S', message: 'm' },
      }),
    );
    expect(markup).toContain('data-elevation="popup-contained"');
  }
  const css = readFileSync(resolve(import.meta.dirname, 'halted-session-popup.css'), 'utf8');
  expect(css).toMatchSource(
    /\.halted-session-popup \{[^}]*overflow-y:auto;[^}]*border-radius:remify\(16px\);[^}]*background:var\(--wa-color-surface-default\);[^}]*box-shadow:var\(--wa-shadow-l\);/,
  );
});

it('offers Minimize in the header of a question, never of a halt notice (HS2-Y1MACR)', () => {
  const base = {
      key: 'k',
      projectId: 'p',
      projectName: 'Project',
      sessionId: 't',
      sessionName: 'Claude',
      message: 'Which?',
    },
    question = String(HaltedSessionPopup({ episode: { ...base, kind: 'question' } })),
    halt = String(HaltedSessionPopup({ episode: { ...base, kind: 'terminal' } }));
  expect(question).toContain('aria-label="Minimize Question"');
  expect(question).toContain('data-action="minimize-halted-session"');
  expect(question).toContain('data-halt-key="k"');
  expect(question.indexOf('data-prompt-minimize')).toBeLessThan(question.indexOf('</header>'));
  expect(halt).not.toContain('data-prompt-minimize');
});

it('offers Continue with the next provider beside Open session on a limit halt only (HS2-NAR3Y0)', () => {
  const episode = {
    key: 'limit',
    kind: 'terminal' as const,
    projectId: 'p',
    projectName: 'Project',
    sessionId: 't',
    sessionName: 'Codex',
    message: 'Usage limit reached.',
  };
  const offered = String(
    HaltedSessionPopup({ episode: { ...episode, continueWith: { tool: 'claude', label: 'Claude Code' } } }),
  );
  const continueButton = /<button[^>]*data-action="continue-halted-session"[^>]*>[\s\S]*?<\/button>/.exec(offered)?.[0];
  expect(continueButton).toContain('Continue with Claude Code');
  expect(continueButton).toContain('data-halt-key="limit"');
  expect(continueButton).toMatch(/data-emphasis="secondary"/);
  // Opening the halted session stays the primary action, after Continue.
  expect(offered).toMatch(/continue-halted-session[\s\S]*data-action="open-halted-session"/);
  expect(String(HaltedSessionPopup({ episode }))).not.toContain('continue-halted-session');
  // A question never offers Continue.
  expect(
    String(
      HaltedSessionPopup({
        episode: {
          ...episode,
          kind: 'question',
          continueWith: { tool: 'claude', label: 'Claude Code' },
          question: { question: 'Which?', tool_use_id: 'x', at: 'now' },
        },
      }),
    ),
  ).not.toContain('continue-halted-session');
});

it('HS2-M6VHW4 keeps pending and uncertain answers truthful and removes unsafe resend', () => {
  for (const delivery of ['pending', 'uncertain'] as const) {
    const markup = String(
      HaltedSessionPopup({
        episode: {
          key: 'delivery',
          kind: 'question',
          projectId: 'p',
          projectName: 'Synthetic',
          sessionId: 't',
          sessionName: 'Codex',
          message: 'Which?',
          question: {
            question: 'Which?',
            tool_use_id: 'item',
            at: 'now',
            delivery,
            questions: [{ question: 'Which?' }],
          },
        },
      }),
    );
    expect(markup).toContain('Open Session');
    expect(markup).not.toContain('Answer in terminal');
    expect(markup).toContain('disabled');
    if (delivery === 'pending') {
      expect(markup).toContain('Sending answer');
      expect(markup).toContain('aria-busy="true"');
    } else {
      expect(markup).toContain('Answer delivery unconfirmed');
      expect(markup).not.toContain('type="submit"');
      expect(markup).toContain('aria-live="polite"');
    }
  }
});
