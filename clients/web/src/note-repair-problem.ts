/** The visible, approved HS2-TTYCWS problem presets. */
export const noteRepairProblemChoices = [
  { value: 'formatting', label: 'Formatting is broken' },
  { value: 'duplicate', label: 'Duplicated text' },
  { value: 'section', label: 'Wrong section' },
  { value: 'other', label: 'Something else' },
];

export function noteRepairProblemDescription(problem: string, details: string): string {
  const choice = noteRepairProblemChoices.find((item) => item.value === problem);
  return [choice?.value === 'other' ? undefined : choice?.label, details.trim()].filter(Boolean).join('. ');
}
