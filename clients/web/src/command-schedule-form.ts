import type {
  DayRule,
  Recurrence,
  RecurrenceKind,
  ScheduleAction,
  ScheduleInput,
  ScheduleView,
} from './command-schedules';

/** The host's floor for sub-day repeats (HS2-29V4ZG); mirrors `MIN_INTERVAL_MINUTES`. */
export const MIN_INTERVAL_MINUTES = 5;

/** The host's hourly ceiling, a year (HS2-REAA6X); mirrors `MAX_INTERVAL_HOURS`. */
export const MAX_INTERVAL_HOURS = 8760;

export interface EveryBounds {
  min: number;
  max: number;
  label: string;
  hint?: string;
}

/** The Every field's unit and bounds for one repeat kind, matching host validation. */
export function everyBounds(repeats: Exclude<RecurrenceKind, 'once'>): EveryBounds {
  if (repeats === 'minutely')
    return {
      min: MIN_INTERVAL_MINUTES,
      max: 1440,
      label: 'Every (Minutes)',
      hint: `Minimum ${MIN_INTERVAL_MINUTES} minutes.`,
    };
  if (repeats === 'hourly') return { min: 1, max: MAX_INTERVAL_HOURS, label: 'Every (Hours)' };
  return { min: 1, max: 365, label: CALENDAR_EVERY_LABELS[repeats] };
}

/** Each calendar repeat names its unit, as the sub-day ones do (HS2-G5ZZEW). Selected Dates
 * has no Every field. */
const CALENDAR_EVERY_LABELS: Record<Exclude<RecurrenceKind, 'once' | 'minutely' | 'hourly'>, string> = {
  daily: 'Every (Days)',
  weekly: 'Every (Weeks)',
  monthly: 'Every (Months)',
  yearly: 'Every (Years)',
  selected_dates: 'Every',
};

export const isSubDay = (kind: RecurrenceKind) => kind === 'minutely' || kind === 'hourly';

/** Every's starting value for each repeat kind: 15 minutes, otherwise one of the kind's units (HS2-1PRBET). */
export const defaultEvery = (repeats: ScheduleFormDraft['repeats']) => (repeats === 'minutely' ? 15 : 1);

/**
 * Change the repeat kind. A new kind measures Every in another unit, so Every resets to that kind's default rather
 * than carrying 15 minutes into 15 days (HS2-1PRBET). Re-selecting the same kind keeps the value inside its bounds.
 */
export function withRepeats(draft: ScheduleFormDraft, repeats: ScheduleFormDraft['repeats']): ScheduleFormDraft {
  if (repeats !== draft.repeats) return { ...draft, repeats, every: String(defaultEvery(repeats)) };
  const { min, max } = everyBounds(repeats),
    every = Number(draft.every);
  const clamped = Number.isFinite(every) ? Math.min(max, Math.max(min, Math.round(every))) : defaultEvery(repeats);
  return { ...draft, repeats, every: String(clamped) };
}

/** The recurrence fields' names, as each draft key and as the shared fields name them (HS2-SEEMXR). */
export type ScheduleField = Exclude<keyof ScheduleFormDraft, 'action' | 'paused' | 'openedStart'>;

const SCHEDULE_TYPES = new Set(['once', 'repeating']);
const REPEAT_KINDS = new Set(['minutely', 'hourly', 'daily', 'weekly', 'monthly', 'yearly', 'selected_dates']);
const DAY_RULES = new Set(['day_of_month', 'last_day', 'weekday_ordinal']);

/**
 * One recurrence field changed, as both the command-schedule dialog and the Triggers… setup apply it (HS2-SEEMXR):
 * weekdays come as a list, a new repeat kind keeps Every inside its bounds, a choice outside its set and an unknown
 * field change nothing.
 */
export function withScheduleField(draft: ScheduleFormDraft, name: string, value: unknown): ScheduleFormDraft {
  const text = typeof value === 'string' ? value : '';
  switch (name) {
    case 'weekdays': {
      const list = Array.isArray(value) ? value : typeof value === 'string' && value ? [value] : [];
      const weekdays = [...new Set(list.map(Number).filter((day) => Number.isInteger(day) && day >= 1 && day <= 7))];
      return { ...draft, weekdays: weekdays.sort((a, b) => a - b) };
    }
    case 'repeats':
      return REPEAT_KINDS.has(text) ? withRepeats(draft, text as ScheduleFormDraft['repeats']) : draft;
    case 'scheduleType':
      return SCHEDULE_TYPES.has(text) ? { ...draft, scheduleType: text as ScheduleFormDraft['scheduleType'] } : draft;
    case 'on':
      return DAY_RULES.has(text) ? { ...draft, on: text as ScheduleFormDraft['on'] } : draft;
    case 'date':
    case 'startDate':
    case 'every':
    case 'month':
    case 'day':
    case 'ordinal':
    case 'weekday':
    case 'selectedDates':
    case 'endDate':
    case 'count':
    case 'includeDates':
    case 'excludeDates':
    case 'time':
    case 'timeZone':
      return { ...draft, [name]: text };
    default:
      return draft;
  }
}

/** The occurrence's local date, plus its time for sub-day kinds. */
export function occurrenceLabel(item: ScheduleView['history'][number]): string {
  return item.occurrence_time ? `${item.occurrence_date} ${item.occurrence_time}` : item.occurrence_date;
}

export interface ScheduleFormDraft {
  scheduleType: 'once' | 'repeating';
  repeats: Exclude<RecurrenceKind, 'once'>;
  date: string;
  startDate: string;
  every: string;
  weekdays: number[];
  month: string;
  on: DayRule['kind'];
  day: string;
  ordinal: string;
  weekday: string;
  selectedDates: string;
  endDate: string;
  count: string;
  includeDates: string;
  /**
   * The form no longer offers include dates; the separate Selected Dates repeat covers specific dates (HS2-VM4P2M).
   * A schedule saved with some keeps the field, so editing it never drops them. Fixed when the draft is read.
   */
  keepsIncludeDates: boolean;
  excludeDates: string;
  time: string;
  timeZone: string;
  /** `command_default` inherits the command's action and saves no override (HS2-17Y2EC). */
  action: ScheduleAction | typeof COMMAND_DEFAULT_ACTION;
  paused: boolean;
  /**
   * `YYYY-MM-DD HH:mm` when a new schedule's form opened, the start it defaults to (HS2-ZRRBCP); empty for a saved
   * schedule. While Starts and the start time still equal it, the Time Range summary reads "Starts now".
   */
  openedStart: string;
}

/** The schedule Action choice that follows the command's own action (HS2-17Y2EC). */
export const COMMAND_DEFAULT_ACTION = 'command_default';

const listDates = (value: string) =>
  value
    .split(/[\s,]+/)
    .map((part) => part.trim())
    .filter(Boolean);

const DATE = String.raw`\d{4}-\d{2}-\d{2}`;
/** A range between two dates: `-`, an en or em dash, `/` or `..`, with or without spaces. */
const RANGE = new RegExp(String.raw`(${DATE})\s*(?:-|–|—|\/|\.\.)\s*(${DATE})`, 'g');

/**
 * A date-list field's items (HS2-63NPWZ): dates and inclusive ranges, separated by commas or whitespace. A range
 * reads `2025-01-01 - 2025-02-01` (or with `/`, `..` or a dash) and is sent as the ISO 8601 interval
 * `2025-01-01/2025-02-01`, the one form the host's shared parser accepts. The host validates each item and names a
 * bad one.
 */
export function parseDateListField(value: string): string[] {
  return listDates(value.replace(RANGE, '$1/$2'));
}

/** Saved date-list items as the field shows them: ranges read `start - end`. */
export function formatDateListField(items: readonly string[] | undefined): string {
  return (items ?? []).map((item) => item.replace('/', ' - ')).join(', ');
}

/**
 * A Day field's days of the month (HS2-GRZ1MD): days and inclusive ranges separated by commas, `1, 3-5`. Returns the
 * sorted, distinct days, or an error naming the first bad item. The host's `parse_day_list` accepts the same syntax.
 */
export function parseDayListField(value: string): { days: number[] } | { error: string } {
  const days = new Set<number>();
  for (const raw of value.split(',')) {
    const item = raw.trim();
    const parts = item.split('-').map((part) => part.trim());
    const numbers = parts.map((part) => (/^\d{1,2}$/.test(part) ? Number(part) : NaN));
    if (parts.length > 2 || numbers.some((day) => !(day >= 1 && day <= 31)))
      return { error: `'${item}' is not a day of the month (1 through 31).` };
    const [from = 0, to = from] = numbers;
    if (to < from) return { error: `The range '${item}' ends before it starts.` };
    for (let day = from; day <= to; day++) days.add(day);
  }
  return { days: [...days].sort((a, b) => a - b) };
}

/** Days of the month as the Day field shows them: runs of three or more collapse to ranges, `1, 3-5`. */
export function formatDayListField(days: readonly number[]): string {
  const sorted = [...new Set(days)].sort((a, b) => a - b);
  const parts: string[] = [];
  for (let index = 0; index < sorted.length;) {
    let end = index;
    while (end + 1 < sorted.length && sorted[end + 1] === (sorted[end] ?? 0) + 1) end++;
    const first = sorted[index],
      last = sorted[end];
    if (end - index >= 2) parts.push(`${first}-${last}`);
    else for (let at = index; at <= end; at++) parts.push(String(sorted[at]));
    index = end + 1;
  }
  return parts.join(', ');
}

/** The Day field's rule: one day keeps the single-day form older hosts read; an invalid field sends no days. */
function dayOfMonthRule(value: string): DayRule {
  const parsed = parseDayListField(value);
  const days = 'days' in parsed ? parsed.days : [];
  return days.length === 1 ? { kind: 'day_of_month', day: days[0] } : { kind: 'day_of_month', days };
}

/** How many days a list of dates and ranges covers, counting each day once (HS2-63NPWZ). */
export function dateListDayCount(items: readonly string[] | undefined): number {
  const days = new Set<number>();
  const day = (raw: string) => Date.parse(`${raw}T00:00:00Z`) / 86_400_000;
  for (const item of items ?? []) {
    const [from = '', to = from] = item.split('/');
    const first = day(from),
      last = day(to);
    if (!Number.isFinite(first) || !Number.isFinite(last)) continue;
    for (let current = first; current <= last && days.size <= 7320; current++) days.add(current);
  }
  return days.size;
}

/** The viewer's local date and minute, `YYYY-MM-DD` and `HH:mm`. */
function localDateTime(now: Date) {
  const parts = new Intl.DateTimeFormat('en-CA', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(now);
  const part = (type: string) => parts.find((item) => item.type === type)?.value ?? '';
  return { date: `${part('year')}-${part('month')}-${part('day')}`, time: `${part('hour')}:${part('minute')}` };
}

/** The viewer's time zone, a new schedule's default. */
export const localTimeZone = () => Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';

/**
 * A new schedule starts now and never ends (HS2-ZRRBCP): Starts and the start time are the moment the form opened, in
 * the viewer's zone, and Ends On and Max Runs are empty.
 */
export function newScheduleDraft(now: Date = new Date()): ScheduleFormDraft {
  const { date: today, time } = localDateTime(now);
  return {
    scheduleType: 'once',
    repeats: 'daily',
    date: today,
    startDate: today,
    every: '1',
    weekdays: [1],
    month: '1',
    on: 'day_of_month',
    day: '1',
    ordinal: '1',
    weekday: '1',
    selectedDates: today,
    endDate: '',
    count: '',
    includeDates: '',
    keepsIncludeDates: false,
    excludeDates: '',
    time,
    timeZone: localTimeZone(),
    action: COMMAND_DEFAULT_ACTION,
    paused: false,
    openedStart: `${today} ${time}`,
  };
}

export function scheduleDraftFromView(view: ScheduleView): ScheduleFormDraft {
  const draft = newScheduleDraft(),
    schedule = view.schedule,
    recurrence = schedule.recurrence;
  const on = recurrence.on;
  return {
    ...draft,
    scheduleType: recurrence.kind === 'once' ? 'once' : 'repeating',
    repeats: recurrence.kind === 'once' ? draft.repeats : recurrence.kind,
    date: recurrence.date ?? draft.date,
    startDate: recurrence.start_date ?? draft.startDate,
    every: String(recurrence.every ?? 1),
    weekdays: recurrence.weekdays ?? draft.weekdays,
    month: String(recurrence.month ?? 1),
    on: on?.kind ?? draft.on,
    day: on?.kind === 'day_of_month' ? formatDayListField(on.days?.length ? on.days : [on.day ?? 1]) : '1',
    ordinal: String(on?.kind === 'weekday_ordinal' ? on.ordinal : 1),
    weekday: String(on?.kind === 'weekday_ordinal' ? on.weekday : 1),
    selectedDates: formatDateListField(recurrence.dates),
    endDate: recurrence.end_date ?? '',
    count: recurrence.count === undefined ? '' : String(recurrence.count),
    includeDates: (recurrence.include_dates ?? []).join(', '),
    keepsIncludeDates: (recurrence.include_dates ?? []).length > 0,
    excludeDates: formatDateListField(recurrence.exclude_dates),
    time: schedule.local_time,
    timeZone: schedule.time_zone,
    action: schedule.action ?? COMMAND_DEFAULT_ACTION,
    paused: schedule.paused,
    openedStart: '',
  };
}

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

/** A `YYYY-MM-DD` date as "Dec 31", with the year when it is not `currentYear`; other text unchanged. */
function shortDate(value: string, currentYear: string): string {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return value;
  const instant = new Date(`${value}T00:00:00Z`);
  if (Number.isNaN(instant.getTime())) return value;
  return new Intl.DateTimeFormat('en', {
    month: 'short',
    day: 'numeric',
    timeZone: 'UTC',
    ...(value.startsWith(`${currentYear}-`) ? {} : { year: 'numeric' }),
  }).format(instant);
}

/**
 * The collapsed Time Range group's summary (HS2-ZRRBCP): the start, the end, and every other value that differs from a
 * new schedule's default, so a set value is never hidden. A start still at the moment the form opened reads "Starts now".
 */
export function timeRangeSummary(draft: ScheduleFormDraft, currentYear = String(new Date().getFullYear())): string {
  const parts = [
    draft.openedStart && draft.openedStart === `${draft.startDate} ${draft.time}`
      ? 'Starts now'
      : `From ${shortDate(draft.startDate, currentYear)} at ${draft.time}`,
    draft.endDate ? `ends ${shortDate(draft.endDate, currentYear)}` : 'never ends',
  ];
  const count = Number(draft.count);
  if (draft.count.trim() && Number.isFinite(count)) parts.push(`max ${plural(count, 'run', 'runs')}`);
  const excluded = dateListDayCount(parseDateListField(draft.excludeDates));
  if (excluded > 0) parts.push(plural(excluded, 'excluded date', 'excluded dates'));
  const included = listDates(draft.includeDates).length;
  if (draft.keepsIncludeDates && included > 0) parts.push(plural(included, 'included date', 'included dates'));
  if (draft.timeZone !== localTimeZone()) parts.push(draft.timeZone);
  return parts.join(' · ');
}

export function scheduleInputFromDraft(draft: ScheduleFormDraft): ScheduleInput {
  let recurrence: Recurrence;
  if (draft.scheduleType === 'once') recurrence = { kind: 'once', date: draft.date };
  else if (draft.repeats === 'selected_dates')
    recurrence = { kind: 'selected_dates', dates: parseDateListField(draft.selectedDates) };
  else {
    recurrence = {
      kind: draft.repeats,
      start_date: draft.startDate,
      every: Number(draft.every),
      ...(draft.endDate ? { end_date: draft.endDate } : {}),
      ...(draft.count ? { count: Number(draft.count) } : {}),
      ...(draft.includeDates ? { include_dates: listDates(draft.includeDates) } : {}),
      ...(draft.excludeDates ? { exclude_dates: parseDateListField(draft.excludeDates) } : {}),
    };
    if (draft.repeats === 'weekly') recurrence.weekdays = draft.weekdays;
    if (draft.repeats === 'monthly' || draft.repeats === 'yearly') {
      recurrence.on =
        draft.on === 'last_day'
          ? { kind: 'last_day' }
          : draft.on === 'day_of_month'
            ? dayOfMonthRule(draft.day)
            : { kind: 'weekday_ordinal', ordinal: Number(draft.ordinal), weekday: Number(draft.weekday) };
      if (draft.repeats === 'yearly') recurrence.month = Number(draft.month);
    }
  }
  return {
    time_zone: draft.timeZone,
    local_time: draft.time,
    ...(draft.action === COMMAND_DEFAULT_ACTION ? {} : { action: draft.action }),
    paused: draft.paused,
    recurrence,
  };
}

const WEEKDAY_NAMES = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'];
const ORDINAL_NAMES: Record<number, string> = {
  1: 'first',
  2: 'second',
  3: 'third',
  4: 'fourth',
  5: 'fifth',
  [-1]: 'last',
};

/** Compact, readable cadence for the command row (HS2-17663F). */
export function scheduleCadence(view: ScheduleView): string {
  const { recurrence, local_time: time, time_zone: zone, paused } = view.schedule;
  if (paused) return 'Paused';
  let cadence: string;
  switch (recurrence.kind) {
    case 'minutely':
      return `Every ${recurrence.every ?? MIN_INTERVAL_MINUTES} minutes from ${time} ${zone}`;
    case 'hourly':
      return `${recurrence.every === 1 ? 'Hourly' : `Every ${recurrence.every ?? 1} hours`} from ${time} ${zone}`;
    case 'once':
      cadence = recurrence.date ?? 'One time';
      break;
    case 'daily':
      cadence = recurrence.every === 1 ? 'Daily' : `Every ${recurrence.every ?? 1} days`;
      break;
    case 'weekly': {
      const days = (recurrence.weekdays ?? []).map((day) => WEEKDAY_NAMES[day - 1] ?? '').filter(Boolean);
      cadence = `Weekly ${days.join(', ')}`;
      break;
    }
    case 'monthly':
    case 'yearly': {
      const on = recurrence.on;
      const day =
        on?.kind === 'last_day'
          ? 'last day'
          : on?.kind === 'day_of_month'
            ? `${(on.days?.length ?? 0) > 1 ? 'days' : 'day'} ${formatDayListField(on.days?.length ? on.days : [on.day ?? 1])}`
            : on?.kind === 'weekday_ordinal'
              ? `${ORDINAL_NAMES[on.ordinal] ?? on.ordinal} ${WEEKDAY_NAMES[on.weekday - 1] ?? ''}`
              : '';
      const month =
        recurrence.kind === 'yearly'
          ? new Intl.DateTimeFormat('en', { month: 'long', timeZone: 'UTC' }).format(
              new Date(Date.UTC(2024, (recurrence.month ?? 1) - 1, 1)),
            )
          : '';
      cadence = `${recurrence.kind === 'monthly' ? 'Monthly' : `Yearly ${month}`} on ${day}`;
      break;
    }
    case 'selected_dates':
      cadence = `${dateListDayCount(recurrence.dates)} selected dates`;
      break;
  }
  return `${cadence} at ${time} ${zone}`;
}

export function scheduleNextRun(view: ScheduleView): string | undefined {
  const instant = view.next_runs[0];
  if (!instant) return undefined;
  try {
    return new Intl.DateTimeFormat('en', {
      timeZone: view.schedule.time_zone,
      month: 'short',
      day: 'numeric',
      year: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
      hourCycle: 'h23',
    }).format(new Date(instant));
  } catch {
    return instant;
  }
}
