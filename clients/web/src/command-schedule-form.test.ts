import { describe, expect, it } from 'vitest';

import {
  COMMAND_DEFAULT_ACTION,
  dateListDayCount,
  everyBounds,
  formatDateListField,
  formatDayListField,
  isSubDay,
  MAX_INTERVAL_HOURS,
  MIN_INTERVAL_MINUTES,
  newScheduleDraft,
  occurrenceLabel,
  parseDateListField,
  parseDayListField,
  scheduleCadence,
  scheduleDraftFromView,
  type ScheduleFormDraft,
  scheduleInputFromDraft,
  timeRangeSummary,
  withRepeats,
  withScheduleField,
} from './command-schedule-form';
import {
  commandClickActionLabel,
  type DayRule,
  LEGACY_COMMAND_ACTION_LABEL,
  parseSchedulePreview,
  parseScheduleView,
  SCHEDULE_ACTION_LABELS,
  SCHEDULE_ACTIONS,
  scheduleActionsFor,
  scheduleInheritedAction,
  scheduleInheritedActionFor,
} from './command-schedules';
import { CommandScheduleDialog } from './components/command-schedule-dialog';

describe('HS2-17663F command schedule form', () => {
  it('round-trips a paused yearly weekday occurrence and preserves its exact date rule', () => {
    const saved = parseScheduleView({
      schedule: {
        command_id: 'review',
        time_zone: 'Asia/Manila',
        local_time: '09:00',
        action: 'reuse_or_new_ai_session',
        paused: true,
        recurrence: {
          kind: 'yearly',
          start_date: '2027-01-01',
          every: 1,
          month: 2,
          on: { kind: 'weekday_ordinal', ordinal: 3, weekday: 1 },
          end_date: '2030-12-31',
          count: 4,
        },
      },
      next_runs: [],
      history: [{ occurrence_date: '2027-02-15', outcome: 'skipped_open_ticket', ticket_slug: 'HS2-EXAMPLE' }],
    });
    const draft = scheduleDraftFromView(saved);
    expect(draft.paused).toBe(true);
    expect(scheduleInputFromDraft(draft)).toEqual({
      time_zone: 'Asia/Manila',
      local_time: '09:00',
      action: 'reuse_or_new_ai_session',
      paused: true,
      recurrence: {
        kind: 'yearly',
        start_date: '2027-01-01',
        every: 1,
        month: 2,
        on: { kind: 'weekday_ordinal', ordinal: 3, weekday: 1 },
        end_date: '2030-12-31',
        count: 4,
      },
    });
  });

  it('switches between one-time, selected dates, and weekly without carrying hidden fields into the request', () => {
    const draft = newScheduleDraft();
    const once = scheduleInputFromDraft({ ...draft, date: '2027-03-12', time: '08:30' });
    expect(once.recurrence).toEqual({ kind: 'once', date: '2027-03-12' });
    const selected = scheduleInputFromDraft({
      ...draft,
      scheduleType: 'repeating',
      repeats: 'selected_dates',
      selectedDates: '2027-03-12, 2027-04-02',
    });
    expect(selected.recurrence).toEqual({ kind: 'selected_dates', dates: ['2027-03-12', '2027-04-02'] });
    const weekly = scheduleInputFromDraft({
      ...draft,
      scheduleType: 'repeating',
      repeats: 'weekly',
      weekdays: [1, 5],
      endDate: '2027-12-31',
    });
    expect(weekly.recurrence).toMatchObject({ kind: 'weekly', weekdays: [1, 5], end_date: '2027-12-31' });
    expect(weekly.recurrence).not.toHaveProperty('dates');
  });

  it('rejects a drifted preview or schedule response before the form uses it', () => {
    expect(() => parseSchedulePreview({ next_runs: ['2027-02-15T01:00:00Z', 12] })).toThrow();
    expect(() => parseScheduleView({ schedule: { command_id: 'x' }, next_runs: [], history: [] })).toThrow();
  });

  it('HS2-NR0VRF accepts a crash-uncertain occurrence without treating it as a retry', () => {
    const view = parseScheduleView({
      schedule: {
        command_id: 'review',
        time_zone: 'Asia/Manila',
        local_time: '09:00',
        action: 'new_ai_session',
        paused: false,
        recurrence: { kind: 'once', date: '2027-02-15' },
      },
      next_runs: [],
      history: [
        {
          occurrence_date: '2027-02-15',
          outcome: 'delivery_uncertain',
          ticket_id: 'source:ticket',
          turn_completed: false,
        },
      ],
    });
    expect(view.history[0]?.outcome).toBe('delivery_uncertain');
    const deliveryFailure = {
      stage: 'accepted_turn',
      reason: 'ai_turn_failed',
      provider_limit: { kind: 'usage_limit', resets_at_ms: 1_800_000_000_000, refused_before_execution: false },
    };
    const diagnostic = { ...view.history[0], delivery_failure: deliveryFailure };
    expect(parseScheduleView({ ...view, history: [diagnostic] }).history).toEqual([diagnostic]);
    expect(() =>
      parseScheduleView({
        ...view,
        history: [{ ...diagnostic, delivery_failure: { ...deliveryFailure, stage: 'unknown' } }],
      }),
    ).toThrow();
    expect(() => parseScheduleView({ ...view, history: [{ ...view.history[0], turn_completed: 'yes' }] })).toThrow();
    const failed = { ...view.history[0], outcome: 'delivery_failed' };
    const delayed = { ...failed, delivery_retry: { failure_count: 1, retry_after_ms: 1_803_000_000_000 } };
    const stopped = { ...failed, delivery_retry: { failure_count: 3 } };
    expect(parseScheduleView({ ...view, history: [delayed, stopped] }).history).toEqual([delayed, stopped]);
    expect(() =>
      parseScheduleView({ ...view, history: [{ ...stopped, delivery_retry: { failure_count: '3' } }] }),
    ).toThrow();
  });
});

describe('HS2-29V4ZG sub-day command schedules', () => {
  const hourly = {
    schedule: {
      command_id: 'cleanup',
      time_zone: 'UTC',
      local_time: '08:30',
      action: 'create_ticket',
      paused: false,
      recurrence: { kind: 'hourly', start_date: '2027-01-01', every: 2, exclude_dates: ['2027-01-02'] },
    },
    next_runs: ['2027-01-01T10:30:00Z'],
    history: [
      { occurrence_date: '2027-01-01', occurrence_time: '08:30', outcome: 'created', ticket_slug: 'HS2-A' },
      { occurrence_date: '2027-01-01', occurrence_time: '10:30', outcome: 'skipped_open_ticket', ticket_slug: 'HS2-A' },
    ],
  };

  it('round-trips an hourly schedule and labels its occurrences with their time', () => {
    const view = parseScheduleView(hourly);
    const draft = scheduleDraftFromView(view);
    expect(draft).toMatchObject({ scheduleType: 'repeating', repeats: 'hourly', every: '2', time: '08:30' });
    expect(scheduleInputFromDraft(draft).recurrence).toEqual({
      kind: 'hourly',
      start_date: '2027-01-01',
      every: 2,
      exclude_dates: ['2027-01-02'],
    });
    expect(view.history.map(occurrenceLabel)).toEqual(['2027-01-01 08:30', '2027-01-01 10:30']);
    expect(occurrenceLabel({ occurrence_date: '2027-01-01', outcome: 'created' })).toBe('2027-01-01');
    expect(scheduleCadence(view)).toBe('Every 2 hours from 08:30 UTC');
    expect(scheduleCadence({ ...view, schedule: { ...view.schedule, recurrence: { kind: 'hourly', every: 1 } } })).toBe(
      'Hourly from 08:30 UTC',
    );
    expect(
      scheduleCadence({ ...view, schedule: { ...view.schedule, recurrence: { kind: 'minutely', every: 15 } } }),
    ).toBe('Every 15 minutes from 08:30 UTC');
  });

  it('names the unit in the Every label for every repeat kind (HS2-G5ZZEW)', () => {
    expect(
      (['minutely', 'hourly', 'daily', 'weekly', 'monthly', 'yearly'] as const).map((kind) => everyBounds(kind).label),
    ).toEqual(['Every (Minutes)', 'Every (Hours)', 'Every (Days)', 'Every (Weeks)', 'Every (Months)', 'Every (Years)']);
  });

  it('shows the minimum interval and keeps Every inside each kind when switching', () => {
    expect(everyBounds('minutely')).toEqual({
      min: MIN_INTERVAL_MINUTES,
      max: 1440,
      label: 'Every (Minutes)',
      hint: 'Minimum 5 minutes.',
    });
    // Any interval up to a year, with no 1-to-24 hint (HS2-REAA6X).
    expect(everyBounds('hourly')).toEqual({ min: 1, max: MAX_INTERVAL_HOURS, label: 'Every (Hours)' });
    expect(MAX_INTERVAL_HOURS).toBe(8760);
    expect(everyBounds('daily')).toEqual({ min: 1, max: 365, label: 'Every (Days)' });
    const daily = { ...newScheduleDraft(), scheduleType: 'repeating' as const };
    const minutes = withRepeats(daily, 'minutely');
    expect(minutes).toMatchObject({ repeats: 'minutely', every: '15' });
    // A new kind measures Every in another unit, so it resets to that kind's default (HS2-1PRBET).
    for (const kind of ['hourly', 'daily', 'weekly', 'monthly', 'yearly', 'selected_dates'] as const)
      expect(withRepeats({ ...minutes, every: '15' }, kind).every, kind).toBe('1');
    expect(withRepeats({ ...minutes, every: '90' }, 'hourly').every).toBe('1');
    expect(withRepeats(withRepeats({ ...daily, every: '3' }, 'weekly'), 'minutely').every).toBe('15');
    expect(withRepeats(withRepeats(minutes, 'daily'), 'minutely').every).toBe('15');
    // Re-selecting the same kind keeps the person's value inside its bounds.
    expect(withRepeats({ ...minutes, every: '30' }, 'minutely').every).toBe('30');
    expect(withRepeats({ ...minutes, every: '2' }, 'minutely').every).toBe('5');
    const hours = withRepeats(daily, 'hourly');
    expect(withRepeats({ ...hours, every: '9000' }, 'hourly').every).toBe(String(MAX_INTERVAL_HOURS));
    expect(withRepeats({ ...hours, every: '' }, 'hourly').every).toBe('1');
    expect(withRepeats({ ...minutes, every: 'x' }, 'minutely').every).toBe('15');
    expect(isSubDay('minutely') && isSubDay('hourly') && !isSubDay('daily')).toBe(true);
    expect(scheduleInputFromDraft(minutes).recurrence).toEqual({
      kind: 'minutely',
      start_date: daily.startDate,
      every: 15,
    });
  });

  it('rejects a drifted occurrence time or recurrence kind', () => {
    expect(() =>
      parseScheduleView({
        ...hourly,
        history: [{ occurrence_date: '2027-01-01', occurrence_time: 830, outcome: 'created' }],
      }),
    ).toThrow();
    expect(() =>
      parseScheduleView({ ...hourly, schedule: { ...hourly.schedule, recurrence: { kind: 'secondly' } } }),
    ).toThrow();
  });
});

describe('HS2-17Y2EC schedule action override', () => {
  const base = {
    command_id: 'review',
    time_zone: 'UTC',
    local_time: '09:00',
    paused: false,
    recurrence: { kind: 'once', date: '2027-03-12' },
  };

  it('defaults a new schedule to the command default and saves no override', () => {
    const draft = newScheduleDraft();
    expect(draft.action).toBe(COMMAND_DEFAULT_ACTION);
    expect(scheduleInputFromDraft(draft)).not.toHaveProperty('action');
    expect(scheduleInputFromDraft({ ...draft, action: 'new_ai_session' }).action).toBe('new_ai_session');
  });

  it('loads an inheriting schedule as the command default and a legacy one as its explicit override', () => {
    const inheriting = parseScheduleView({
      schedule: base,
      effective_action: 'reuse_or_new_ai_session',
      next_runs: [],
      history: [],
    });
    expect(inheriting.effective_action).toBe('reuse_or_new_ai_session');
    expect(scheduleDraftFromView(inheriting).action).toBe(COMMAND_DEFAULT_ACTION);
    expect(scheduleInputFromDraft(scheduleDraftFromView(inheriting))).not.toHaveProperty('action');
    // A record stored before HS2-17Y2EC always carried an action: it stays an explicit choice.
    const legacy = parseScheduleView({ schedule: { ...base, action: 'create_ticket' }, next_runs: [], history: [] });
    expect(legacy.effective_action).toBeUndefined();
    expect(scheduleDraftFromView(legacy).action).toBe('create_ticket');
    expect(scheduleInputFromDraft(scheduleDraftFromView(legacy)).action).toBe('create_ticket');
  });

  it('rejects unknown actions in either the override or the effective action', () => {
    expect(() => parseScheduleView({ schedule: { ...base, action: 'run' }, next_runs: [], history: [] })).toThrow();
    expect(() => parseScheduleView({ schedule: base, effective_action: 'run', next_runs: [], history: [] })).toThrow();
  });

  it('names the click and inherited actions from one label table', () => {
    expect(commandClickActionLabel(undefined)).toBe(LEGACY_COMMAND_ACTION_LABEL);
    for (const action of SCHEDULE_ACTIONS) expect(commandClickActionLabel(action)).toBe(SCHEDULE_ACTION_LABELS[action]);
    // Schedules never sent the legacy idle-session signal, so an unset command inherits ticket-only.
    expect(scheduleInheritedAction(undefined)).toBe('create_ticket');
    expect(scheduleInheritedAction('new_ai_session')).toBe('new_ai_session');
  });

  it('offers Use Command Default naming the inherited action in the shipped dialog', () => {
    const markup = String(
      CommandScheduleDialog({ commandTitle: 'Review', commandAction: 'new_ai_session', draft: newScheduleDraft() }),
    );
    expect(markup).toContain('Use Command Default (Auto-Start in a New AI Session)');
    for (const action of SCHEDULE_ACTIONS) expect(markup).toContain(SCHEDULE_ACTION_LABELS[action]);
    expect(String(CommandScheduleDialog({ draft: newScheduleDraft() }))).toContain(
      'Use Command Default (Create Ticket Only)',
    );
  });
});

describe('HS2-8J7ZRF shell and program schedules', () => {
  const base = {
    command_id: 'nightly',
    time_zone: 'UTC',
    local_time: '09:00',
    paused: false,
    recurrence: { kind: 'daily', start_date: '2027-01-01', every: 1 },
  };

  it('offers Run Command and Create Ticket Only, defaulting to Run Command', () => {
    for (const kind of ['shell', 'program'] as const) {
      expect(scheduleActionsFor(kind)).toEqual(['run_command', 'create_ticket']);
      expect(scheduleInheritedActionFor(kind, undefined)).toBe('run_command');
      // An AI default left on a non-AI definition never leaks into its schedule.
      expect(scheduleInheritedActionFor(kind, 'new_ai_session')).toBe('run_command');
      const markup = String(CommandScheduleDialog({ commandKind: kind, draft: newScheduleDraft() }));
      expect(markup).toContain('Use Command Default (Run Command)');
      expect(markup).toContain('Create Ticket Only');
      expect(markup).not.toContain(SCHEDULE_ACTION_LABELS.new_ai_session);
      expect(markup).not.toContain(SCHEDULE_ACTION_LABELS.reuse_or_new_ai_session);
    }
    expect(scheduleActionsFor('ai')).toEqual(SCHEDULE_ACTIONS);
    expect(scheduleInheritedActionFor('ai', undefined)).toBe('create_ticket');
    expect(String(CommandScheduleDialog({ commandKind: 'ai', draft: newScheduleDraft() }))).not.toContain(
      SCHEDULE_ACTION_LABELS.run_command,
    );
  });

  it('shows the confirmation message only while the schedule runs the command', () => {
    const confirmation = 'Run the synthetic nightly build?';
    const dialog = (action: ScheduleFormDraft['action'], kind: 'shell' | 'ai' = 'shell') =>
      String(
        CommandScheduleDialog({
          commandKind: kind,
          commandConfirmation: confirmation,
          draft: { ...newScheduleDraft(), action },
        }),
      );
    for (const action of [COMMAND_DEFAULT_ACTION, 'run_command'] as const) {
      expect(dialog(action)).toContain('Saving Confirms Scheduled Runs');
      expect(dialog(action)).toContain(confirmation);
    }
    expect(dialog('create_ticket')).not.toContain(confirmation);
    expect(dialog(COMMAND_DEFAULT_ACTION, 'ai')).not.toContain(confirmation);
    expect(
      String(CommandScheduleDialog({ commandKind: 'shell', commandConfirmation: '  ', draft: newScheduleDraft() })),
    ).not.toContain('Saving Confirms Scheduled Runs');
  });

  it('parses Run Command schedules and their Job ids, and saves the override', () => {
    const view = parseScheduleView({
      schedule: { ...base, action: 'run_command' },
      effective_action: 'run_command',
      next_runs: [],
      history: [{ occurrence_date: '2027-01-01', outcome: 'delivered', turn_completed: true, job_id: '01JOB' }],
    });
    expect(view.effective_action).toBe('run_command');
    expect(view.history[0]?.job_id).toBe('01JOB');
    const draft = scheduleDraftFromView(view);
    expect(draft.action).toBe('run_command');
    expect(scheduleInputFromDraft(draft).action).toBe('run_command');
    expect(scheduleInputFromDraft({ ...draft, action: COMMAND_DEFAULT_ACTION }).action).toBeUndefined();
    expect(() =>
      parseScheduleView({
        schedule: base,
        next_runs: [],
        history: [{ occurrence_date: 'x', outcome: 'created', job_id: 7 }],
      }),
    ).toThrow();
  });
});

describe('HS2-SEEMXR one field change for both schedule forms', () => {
  it('applies each recurrence field and ignores unknown fields and out-of-set choices', () => {
    const draft = { ...newScheduleDraft(), scheduleType: 'repeating' as const, repeats: 'daily' as const };
    expect(withScheduleField(draft, 'scheduleType', 'once').scheduleType).toBe('once');
    expect(withScheduleField(draft, 'scheduleType', 'sometimes')).toBe(draft);
    expect(withScheduleField(draft, 'repeats', 'minutely')).toMatchObject({ repeats: 'minutely', every: '15' });
    expect(withScheduleField(draft, 'repeats', 'fortnightly')).toBe(draft);
    expect(withScheduleField(draft, 'weekdays', ['7', '1', '1', '9']).weekdays).toEqual([1, 7]);
    expect(withScheduleField(draft, 'weekdays', '3').weekdays).toEqual([3]);
    expect(withScheduleField(draft, 'weekdays', undefined).weekdays).toEqual([]);
    expect(withScheduleField(draft, 'on', 'last_day').on).toBe('last_day');
    expect(withScheduleField(draft, 'on', 'first_day')).toBe(draft);
    for (const field of [
      'date',
      'startDate',
      'every',
      'month',
      'day',
      'ordinal',
      'weekday',
      'selectedDates',
      'endDate',
      'count',
      'includeDates',
      'excludeDates',
      'time',
      'timeZone',
    ] as const)
      expect(withScheduleField(draft, field, 'x')[field], field).toBe('x');
    expect(withScheduleField(draft, 'action', 'run')).toBe(draft);
    expect(withScheduleField(draft, 'paused', true)).toBe(draft);
    expect(withScheduleField(draft, 'bogus', 'x')).toBe(draft);
    // Edit, reset to a new draft, edit again: nothing of the first edit is left.
    const edited = withScheduleField(withScheduleField(draft, 'repeats', 'weekly'), 'weekdays', ['2', '4']);
    const again = withScheduleField(newScheduleDraft(), 'endDate', '2027-01-01');
    expect(edited.weekdays).toEqual([2, 4]);
    expect(again.weekdays).toEqual([1]);
    expect(again.repeats).toBe('daily');
  });
});

describe('HS2-VM4P2M include dates only on schedules saved with them', () => {
  const weekly = (include_dates?: string[]) =>
    parseScheduleView({
      schedule: {
        command_id: 'cleanup',
        time_zone: 'UTC',
        local_time: '08:30',
        paused: false,
        recurrence: {
          kind: 'weekly',
          start_date: '2027-01-04',
          every: 1,
          weekdays: [1],
          ...(include_dates ? { include_dates } : {}),
        },
      },
      next_runs: [],
      history: [],
    });
  const markup = (draft: ReturnType<typeof newScheduleDraft>) => String(CommandScheduleDialog({ draft }));

  it('leaves the field out of a new repeating schedule and of a saved one without include dates', () => {
    const draft = { ...newScheduleDraft(), scheduleType: 'repeating' as const };
    expect(draft.keepsIncludeDates).toBe(false);
    expect(markup(draft)).not.toContain('Include Dates');
    expect(markup(draft)).toContain('Exclude Dates');
    const saved = scheduleDraftFromView(weekly());
    expect(saved.keepsIncludeDates).toBe(false);
    expect(markup(saved)).not.toContain('Include Dates');
    expect(scheduleInputFromDraft(saved).recurrence).not.toHaveProperty('include_dates');
  });

  it('keeps and saves the include dates of a schedule saved with them, and clearing them keeps the field', () => {
    const saved = scheduleDraftFromView(weekly(['2027-01-09', '2027-01-16']));
    expect(saved.keepsIncludeDates).toBe(true);
    expect(markup(saved)).toContain('Include Dates');
    expect(scheduleInputFromDraft(saved).recurrence.include_dates).toEqual(['2027-01-09', '2027-01-16']);
    const cleared = withScheduleField(saved, 'includeDates', '');
    expect(cleared.keepsIncludeDates).toBe(true);
    expect(markup(cleared)).toContain('Include Dates');
    expect(scheduleInputFromDraft(cleared).recurrence).not.toHaveProperty('include_dates');
  });
});

describe('HS2-63NPWZ date ranges in date-list fields', () => {
  it('sends dates and ranges in every accepted spelling as dates and ISO intervals', () => {
    expect(
      parseDateListField(
        '2027-01-05, 2027-02-01 - 2027-02-14,2027-03-01/2027-03-02 2027-04-01..2027-04-03\n2027-05-01–2027-05-02 2027-06-01-2027-06-02',
      ),
    ).toEqual([
      '2027-01-05',
      '2027-02-01/2027-02-14',
      '2027-03-01/2027-03-02',
      '2027-04-01/2027-04-03',
      '2027-05-01/2027-05-02',
      '2027-06-01/2027-06-02',
    ]);
    expect(parseDateListField('  ')).toEqual([]);
    // Malformed items pass through for the host to name.
    expect(parseDateListField('2027-1-5, soon - later')).toEqual(['2027-1-5', 'soon', '-', 'later']);
  });

  it('shows saved ranges with a dash, round-trips them and counts the days they cover', () => {
    expect(formatDateListField(['2027-01-05', '2027-02-01/2027-02-14'])).toBe('2027-01-05, 2027-02-01 - 2027-02-14');
    expect(formatDateListField(undefined)).toBe('');
    const view = parseScheduleView({
      schedule: {
        command_id: 'cleanup',
        time_zone: 'UTC',
        local_time: '08:30',
        paused: false,
        recurrence: { kind: 'selected_dates', dates: ['2027-02-10', '2027-01-30/2027-02-02'] },
      },
      next_runs: [],
      history: [],
    });
    const draft = scheduleDraftFromView(view);
    expect(draft.selectedDates).toBe('2027-02-10, 2027-01-30 - 2027-02-02');
    expect(scheduleInputFromDraft(draft).recurrence.dates).toEqual(['2027-02-10', '2027-01-30/2027-02-02']);
    const weekly = scheduleInputFromDraft({
      ...newScheduleDraft(),
      scheduleType: 'repeating',
      repeats: 'weekly',
      excludeDates: '2027-12-24 - 2028-01-01',
    }).recurrence;
    expect(weekly.exclude_dates).toEqual(['2027-12-24/2028-01-01']);
    expect(dateListDayCount(['2027-02-10', '2027-01-30/2027-02-02', '2027-02-01'])).toBe(5);
    expect(dateListDayCount(['2028-02-28/2028-03-01'])).toBe(3);
    expect(dateListDayCount(['nonsense'])).toBe(0);
    expect(scheduleCadence(view)).toContain('5 selected dates');
  });
});

describe('HS2-GRZ1MD several days of the month', () => {
  it('parses days and ranges, naming the first bad item', () => {
    expect(parseDayListField('1,3-5')).toEqual({ days: [1, 3, 4, 5] });
    expect(parseDayListField(' 31 , 1 - 2, 2 ')).toEqual({ days: [1, 2, 31] });
    expect(parseDayListField('0')).toEqual({ error: "'0' is not a day of the month (1 through 31)." });
    expect(parseDayListField('1,,3')).toEqual({ error: "'' is not a day of the month (1 through 31)." });
    expect(parseDayListField('1-2-3')).toEqual({ error: "'1-2-3' is not a day of the month (1 through 31)." });
    expect(parseDayListField('5-3')).toEqual({ error: "The range '5-3' ends before it starts." });
    expect(formatDayListField([5, 1, 3, 4, 4])).toBe('1, 3-5');
    expect(formatDayListField([1, 2, 10, 11, 12, 31])).toBe('1, 2, 10-12, 31');
  });

  it('saves one day in the single-day form, several as a list, and reads both back', () => {
    const monthly = (day: string) =>
      scheduleInputFromDraft({
        ...newScheduleDraft(),
        scheduleType: 'repeating',
        repeats: 'monthly',
        on: 'day_of_month',
        day,
      }).recurrence.on;
    expect(monthly('15')).toEqual({ kind: 'day_of_month', day: 15 });
    expect(monthly('1,3-5')).toEqual({ kind: 'day_of_month', days: [1, 3, 4, 5] });
    expect(monthly('nope')).toEqual({ kind: 'day_of_month', days: [] });
    const view = (on: DayRule, month = 3) =>
      parseScheduleView({
        schedule: {
          command_id: 'cleanup',
          time_zone: 'UTC',
          local_time: '08:30',
          paused: false,
          recurrence: { kind: 'yearly', start_date: '2027-01-01', every: 1, month, on },
        },
        next_runs: [],
        history: [],
      });
    expect(scheduleDraftFromView(view({ kind: 'day_of_month', day: 15 })).day).toBe('15');
    const several = view({ kind: 'day_of_month', days: [1, 3, 4, 5] });
    expect(scheduleDraftFromView(several).day).toBe('1, 3-5');
    expect(scheduleCadence(several)).toBe('Yearly March on days 1, 3-5 at 08:30 UTC');
    expect(scheduleCadence(view({ kind: 'day_of_month', day: 15 }, 1))).toBe('Yearly January on day 15 at 08:30 UTC');
  });
});

describe('HS2-ZRRBCP a repeating schedule starts now and never ends', () => {
  const opened = new Date(2026, 11, 5, 7, 42, 30);
  const repeating = (kind: ScheduleFormDraft['repeats']) => ({
    ...newScheduleDraft(opened),
    scheduleType: 'repeating' as const,
    repeats: kind,
  });

  it('defaults Starts and the start time to the moment the form opened, with no end or run limit', () => {
    const draft = newScheduleDraft(opened);
    expect(draft).toMatchObject({ startDate: '2026-12-05', date: '2026-12-05', time: '07:42', endDate: '', count: '' });
    expect(draft.openedStart).toBe('2026-12-05 07:42');
    const recurrence = scheduleInputFromDraft(repeating('daily')).recurrence;
    expect(recurrence).toMatchObject({ kind: 'daily', start_date: '2026-12-05', every: 1 });
    expect(recurrence).not.toHaveProperty('end_date');
    expect(recurrence).not.toHaveProperty('count');
    expect(scheduleInputFromDraft(repeating('hourly')).local_time).toBe('07:42');
  });

  it('summarizes the collapsed Time Range with every value that is not a default', () => {
    const draft = repeating('daily');
    expect(timeRangeSummary(draft, '2026')).toBe('Starts now · never ends');
    // Editing the start or start time is no longer "now"; a saved schedule never is.
    expect(timeRangeSummary(withScheduleField(draft, 'time', '09:00'), '2026')).toBe(
      'From Dec 5 at 09:00 · never ends',
    );
    expect(timeRangeSummary({ ...draft, openedStart: '' }, '2026')).toBe('From Dec 5 at 07:42 · never ends');
    const full = {
      ...draft,
      startDate: '2027-01-04',
      endDate: '2027-03-31',
      count: '1',
      excludeDates: '2027-02-01 - 2027-02-03, 2027-02-10',
      timeZone: draft.timeZone === 'UTC' ? 'Pacific/Kiritimati' : 'UTC',
    };
    expect(timeRangeSummary(full, '2026')).toBe(
      `From Jan 4, 2027 at 07:42 · ends Mar 31, 2027 · max 1 run · 4 excluded dates · ${full.timeZone}`,
    );
    expect(timeRangeSummary({ ...full, count: '3', excludeDates: '2027-02-01' }, '2027')).toContain(
      'From Jan 4 at 07:42 · ends Mar 31 · max 3 runs · 1 excluded date',
    );
    // A saved schedule's include dates are counted too, so they are never hidden.
    expect(
      timeRangeSummary({ ...draft, keepsIncludeDates: true, includeDates: '2027-01-01, 2027-01-02' }, '2026'),
    ).toBe('Starts now · never ends · 2 included dates');
  });

  it('puts Repeats and Every first and the range fields in a collapsed Time Range for every repeating kind', () => {
    for (const kind of ['minutely', 'hourly', 'daily', 'weekly', 'monthly', 'yearly'] as const) {
      const markup = String(CommandScheduleDialog({ draft: repeating(kind) }));
      const details = markup.indexOf('<details');
      expect(details, kind).toBeGreaterThan(markup.indexOf('Repeats'));
      expect(details, kind).toBeGreaterThan(markup.indexOf(everyBounds(kind).label));
      expect(markup.slice(details, markup.indexOf('>', details)), kind).not.toMatch(/\sopen/);
      expect(markup, kind).toContain('Starts now · never ends');
      const range = markup.slice(details, markup.indexOf('</details>'));
      for (const label of ['Starts', 'Start Time', 'Ends On', 'Time Zone', 'Max Runs', 'Exclude Dates'])
        expect(range, `${kind} ${label}`).toContain(label);
      expect(markup, kind).not.toContain('After Runs');
      expect(markup, kind).not.toContain('First Run');
      // The Action follows the Time Range.
      expect(markup.indexOf('</details>'), kind).toBeLessThan(markup.lastIndexOf('Action'));
    }
  });

  it('keeps the run time and zone in view for one-time and selected-date schedules', () => {
    for (const draft of [newScheduleDraft(opened), repeating('selected_dates')]) {
      const markup = String(CommandScheduleDialog({ draft }));
      expect(markup).not.toContain('<details');
      expect(markup).toContain('Time (24-hour)');
      expect(markup).toContain('Time Zone');
    }
  });
});
