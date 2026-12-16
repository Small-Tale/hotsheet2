import { expect, test } from 'vitest';

import { terminalQuestionAnswers } from './terminal-question-answer';

test('collects choices, multiple selections and free text across questions', () => {
  const data = new FormData();
  data.append('choice-0', '1');
  data.append('choice-1', '0');
  data.append('choice-1', 'other');
  data.append('other-1', '  Custom  ');
  data.append('other-2', ' typed answer ');
  expect(
    terminalQuestionAnswers(
      [
        { question: 'One?', options: [{ label: 'A' }, { label: 'B' }] },
        { question: 'Two?', multiSelect: true, options: [{ label: 'C' }] },
        { question: 'Three?' },
      ],
      data,
    ),
  ).toEqual({
    byTitle: { 'One?': 'B', 'Two?': 'C, Custom', 'Three?': 'typed answer' },
    inOrder: ['B', 'C, Custom', 'typed answer'],
  });
});

test('rejects partial, ambiguous, and empty answers', () => {
  const questions = [{ question: 'One?', options: [{ label: 'A' }] }, { question: 'Two?' }];
  const data = new FormData();
  data.append('choice-0', '0');
  expect(terminalQuestionAnswers(questions, data)).toBeUndefined();
  data.append('other-1', 'text');
  expect(terminalQuestionAnswers(questions, data)).toEqual({
    byTitle: { 'One?': 'A', 'Two?': 'text' },
    inOrder: ['A', 'text'],
  });
  // A Claude question cannot repeat a title: its title-keyed answer map would lose one.
  expect(terminalQuestionAnswers([{ question: 'Same?' }, { question: 'Same?' }], data)).toBeUndefined();
});

test('keeps each answer to a repeated Codex title by position (HS2-56T9X6)', () => {
  const questions = [
    { question: 'Same?', options: [{ label: 'Alpha' }, { label: 'Beta' }] },
    { question: 'Same?', options: [{ label: 'Alpha' }, { label: 'Beta' }] },
  ];
  const data = new FormData();
  data.append('choice-0', '0');
  // Every question still needs its own answer.
  expect(terminalQuestionAnswers(questions, data, { repeatedTitles: true })).toBeUndefined();
  data.append('choice-1', '1');
  expect(terminalQuestionAnswers(questions, data, { repeatedTitles: true })).toEqual({
    byTitle: { 'Same?': 'Alpha' },
    inOrder: ['Alpha', 'Beta'],
  });
  expect(terminalQuestionAnswers(questions, data)).toBeUndefined();
});
