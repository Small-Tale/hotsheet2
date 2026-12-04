/** The Weekly schedule's weekdays (HS2-22PBR7): a Kerf CheckboxGroup. */
const WEEKDAY_GROUP = '[data-schedule-weekdays]';

/**
 * A weekday checkbox's change carries only its own box, so the readers take the group's whole checked set instead:
 * the values of every checked box in the changed box's group, in choice order. Anything else is undefined.
 */
export function scheduleWeekdaysValue(target: Element): string[] | undefined {
  if (!(target instanceof HTMLInputElement) || target.type !== 'checkbox') return undefined;
  const group = target.closest(WEEKDAY_GROUP);
  if (!group) return undefined;
  return [...group.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')]
    .filter((box) => box.name === target.name && box.checked)
    .map((box) => box.value);
}
