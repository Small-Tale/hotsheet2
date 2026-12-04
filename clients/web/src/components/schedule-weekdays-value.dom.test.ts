import { describe, expect, it } from 'vitest';

import { scheduleWeekdaysValue } from './schedule-weekdays-value';

function group(checked: string[], name = 'weekdays') {
  const root = document.createElement('div');
  root.dataset.scheduleWeekdays = 'true';
  root.innerHTML = ['1', '2', '3', '4', '5', '6', '7']
    .map((day) => `<input type="checkbox" name="${name}" value="${day}"${checked.includes(day) ? ' checked' : ''}>`)
    .join('');
  document.body.replaceChildren(root);
  return root;
}

describe('scheduleWeekdaysValue (HS2-22PBR7)', () => {
  it('reads every checked weekday of the changed box’s group in choice order', () => {
    const root = group(['5', '1', '3']);
    const friday = root.querySelector<HTMLInputElement>('[value="5"]')!;
    expect(scheduleWeekdaysValue(friday)).toEqual(['1', '3', '5']);
  });

  it('drops a day the change unchecked, and reads an empty set when none stay checked', () => {
    const root = group(['2']);
    const tuesday = root.querySelector<HTMLInputElement>('[value="2"]')!;
    tuesday.checked = false;
    expect(scheduleWeekdaysValue(tuesday)).toEqual([]);
    tuesday.checked = true;
    expect(scheduleWeekdaysValue(tuesday)).toEqual(['2']);
  });

  it('keeps to the box’s own name inside the group', () => {
    const root = group(['1'], 'trigger-schedule-weekdays');
    root.insertAdjacentHTML('beforeend', '<input type="checkbox" name="other" value="9" checked>');
    expect(scheduleWeekdaysValue(root.querySelector<HTMLInputElement>('[value="1"]')!)).toEqual(['1']);
  });

  it('leaves other fields to their own readers', () => {
    const outside = document.createElement('input');
    outside.type = 'checkbox';
    outside.name = 'trigger-enabled';
    document.body.replaceChildren(outside);
    expect(scheduleWeekdaysValue(outside)).toBeUndefined();
    const text = document.createElement('input');
    group([]).append(text);
    expect(scheduleWeekdaysValue(text)).toBeUndefined();
    expect(scheduleWeekdaysValue(document.createElement('div'))).toBeUndefined();
  });
});
