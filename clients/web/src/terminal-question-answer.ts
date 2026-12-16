import type { TerminalQuestion } from './api';

/**
 * A complete answer to an agent's question: the title-keyed map Claude's AskUserQuestion tool
 * expects, and the same answers in the order asked. A Codex prompt can repeat a title, which the
 * map cannot hold, so Codex takes the ordered list (HS2-56T9X6).
 */
export interface TerminalQuestionAnswers {
  byTitle: Record<string, string>;
  inOrder: string[];
}

/**
 * Extract a complete answer from the prompt form. Repeated titles are refused unless
 * `repeatedTitles` is set, as it is for a Codex question, which identifies each question by position.
 */
export function terminalQuestionAnswers(
  questions: NonNullable<TerminalQuestion['questions']>,
  data: FormData,
  { repeatedTitles = false }: { repeatedTitles?: boolean } = {},
): TerminalQuestionAnswers | undefined {
  if (questions.length === 0 || questions.length > 4) return;
  const byTitle: Record<string, string> = {};
  const inOrder: string[] = [];
  for (const [index, question] of questions.entries()) {
    if (!question.question || (!repeatedTitles && Object.hasOwn(byTitle, question.question))) return;
    const options = question.options ?? [];
    const selected = data.getAll(`choice-${index}`).map(String);
    const other = data.get(`other-${index}`);
    const free = typeof other === 'string' ? other.trim() : '';
    const labels = selected.flatMap((choice) => {
      if (choice === 'other') return free ? [free] : [];
      const optionIndex = Number(choice);
      return Number.isInteger(optionIndex) && options[optionIndex] ? [options[optionIndex].label] : [];
    });
    if (options.length === 0 && free) labels.push(free);
    if ((!question.multiSelect && labels.length !== 1) || labels.length === 0) return;
    const answer = labels.join(', ');
    // A repeated title keeps its first answer in the map; the ordered list keeps every answer.
    if (!Object.hasOwn(byTitle, question.question)) byTitle[question.question] = answer;
    inOrder.push(answer);
  }
  return { byTitle, inOrder };
}
