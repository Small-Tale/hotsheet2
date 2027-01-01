//! Local AI-command schedules and durable occurrence state (HS2-G5J2E7).
//!
//! A schedule belongs to one command in one checkout. The local settings file is the
//! authority on this host; ticket tags provide the cross-restart occurrence identity.

use serde::{Deserialize, Serialize};
use time::{Date, Month, PrimitiveDateTime, Time};

pub const SETTING: &str = "command_schedules";
pub const HISTORY_LIMIT: usize = 50;
/// The floor for sub-day repeats (HS2-29V4ZG). Each occurrence writes local settings and
/// creates or checks a ticket, and an AI action can start a session that takes minutes;
/// five minutes matches the common cron-service floor and bounds a runaway schedule to
/// 288 evaluations a day.
pub const MIN_INTERVAL_MINUTES: u16 = 5;
/// A minute interval may span at most one day; longer cadences use Daily or Hourly.
pub const MAX_INTERVAL_MINUTES: u16 = 1440;
/// An hour interval may span days (HS2-REAA6X): 37 or 1000 hours run on the same wall-clock
/// grid. The bound is a year, like a date kind's `every`, so the next three runs always fall
/// inside the host's twenty-year search. An include date adds the grid slots that fall on
/// it, so on an interval over a day it may add none.
pub const MAX_INTERVAL_HOURS: u16 = 8760;

/// What running a command does once its ticket exists. An AI command carries an optional
/// default and a schedule an optional override (HS2-17Y2EC). A shell or program schedule
/// offers only [`Self::RunCommand`] and [`Self::CreateTicket`] (HS2-8J7ZRF).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleAction {
    CreateTicket,
    NewAiSession,
    ReuseOrNewAiSession,
    /// Claim the occurrence ticket and run the shell or program command as a background Job
    /// (HS2-8J7ZRF). The default for a shell or program schedule.
    RunCommand,
}

impl ScheduleAction {
    /// Whether this action starts an AI session.
    pub fn is_ai_session(self) -> bool {
        matches!(self, Self::NewAiSession | Self::ReuseOrNewAiSession)
    }
}

/// The action a scheduled occurrence or headless run performs (HS2-17Y2EC): the schedule's
/// explicit override, else the command's own action, else **Create Ticket Only**. A command
/// without an action keeps the legacy sidebar click (queue plus an optional idle-session
/// signal), which schedules never had, so schedules treat it as ticket-only.
pub fn resolve_action(
    schedule_override: Option<ScheduleAction>,
    command_action: Option<ScheduleAction>,
) -> ScheduleAction {
    schedule_override
        .or(command_action)
        .unwrap_or(ScheduleAction::CreateTicket)
}

/// [`resolve_action`] for a command of `kind` (HS2-8J7ZRF). A shell or program command has no
/// action of its own, so its schedule runs the command unless it overrides with
/// **Create Ticket Only**.
pub fn resolve_action_for(
    kind: crate::commands::CommandKind,
    schedule_override: Option<ScheduleAction>,
    command_action: Option<ScheduleAction>,
) -> ScheduleAction {
    if kind == crate::commands::CommandKind::Ai {
        resolve_action(schedule_override, command_action)
    } else {
        schedule_override.unwrap_or(ScheduleAction::RunCommand)
    }
}

/// Whether a schedule override suits a command of `kind` (HS2-8J7ZRF): AI commands start
/// sessions or queue a ticket; shell and program commands run or queue a ticket.
pub fn check_action(
    kind: crate::commands::CommandKind,
    action: Option<ScheduleAction>,
) -> Result<(), String> {
    match (kind, action) {
        (crate::commands::CommandKind::Ai, Some(ScheduleAction::RunCommand)) => {
            Err("Run Command is for shell and program commands".into())
        }
        (crate::commands::CommandKind::Ai, _) | (_, None | Some(ScheduleAction::CreateTicket)) => {
            Ok(())
        }
        (_, Some(ScheduleAction::RunCommand)) => Ok(()),
        (_, Some(_)) => {
            Err("a shell or program schedule runs the command or creates its ticket only".into())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecurrenceKind {
    Once,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    SelectedDates,
    /// Every N minutes on the local wall clock from the start date and time (HS2-29V4ZG).
    Minutely,
    /// Every N hours on the local wall clock from the start date and time (HS2-29V4ZG).
    Hourly,
}

impl RecurrenceKind {
    /// Sub-day kinds identify an occurrence by local date and time, not date alone.
    pub fn is_sub_day(self) -> bool {
        matches!(self, Self::Minutely | Self::Hourly)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DayRule {
    /// One day of the month (`day`), or several (`days`, HS2-GRZ1MD). A schedule
    /// saved before HS2-GRZ1MD has `day`; writers keep `day` for a single day so
    /// older hosts still read it. A listed day a month lacks is skipped, as a single
    /// 31 always was.
    DayOfMonth {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day: Option<u8>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        days: Vec<u8>,
    },
    LastDay,
    WeekdayOrdinal {
        ordinal: i8,
        weekday: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recurrence {
    pub kind: RecurrenceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<u16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weekdays: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<DayRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub month: Option<u8>,
    /// Selected dates: each item a `YYYY-MM-DD` date or an inclusive `start/end` range
    /// (HS2-63NPWZ, see [`parse_date_list`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dates: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u16>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_dates: Vec<String>,
    /// Dates or inclusive `start/end` ranges to skip (HS2-63NPWZ).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_dates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSchedule {
    pub command_id: String,
    pub time_zone: String,
    pub local_time: String,
    /// The explicit action override. Absent means "Use command default" (HS2-17Y2EC); a
    /// record stored before HS2-17Y2EC always has one, so it keeps its behavior unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<ScheduleAction>,
    #[serde(default)]
    pub paused: bool,
    pub recurrence: Recurrence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OccurrenceOutcome {
    Created,
    SkippedOpenTicket,
    DeliveryPending,
    /// The exact ticket is claimed and the turn may have been sent. A restart must
    /// reconcile this state rather than send the prompt again (HS2-NR0VRF).
    DeliveryDispatching,
    Delivered,
    DeliveryFailed,
    /// The host died before it could confirm whether the provider turn finished.
    DeliveryUncertain,
}

/// Durable automatic retry state for one failed scheduled delivery (HS2-NAB1DA).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeliveryRetry {
    pub failure_count: u8,
    /// Earliest next automatic attempt. A failed record with no deadline has stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<i64>,
}

/// How far an AI command got before the host recorded a delivery failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandDeliveryStage {
    Preparation,
    AcceptedTurn,
    Uncertain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandDeliveryFailure {
    pub stage: CommandDeliveryStage,
    /// Stable host reason code. Provider messages are not retained here.
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_limit: Option<crate::sync_ai::ProviderLimit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OccurrenceResult {
    pub occurrence_date: String,
    /// Local `HH:mm` of a sub-day occurrence (HS2-29V4ZG). Absent for date-only kinds,
    /// whose records keep their original shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence_time: Option<String>,
    pub outcome: OccurrenceOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_slug: Option<String>,
    /// None is a pre-HS2-NR0VRF record, whose accepted turns cannot be audited
    /// retroactively. New records use Some(false) until completion is observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_completed: Option<bool>,
    /// Backoff for a failure known to have occurred before dispatch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_retry: Option<DeliveryRetry>,
    /// Most recent failure for this exact ticket, cleared on confirmed completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_failure: Option<CommandDeliveryFailure>,
    /// Provider that accepted the turn, including a safely selected backup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_tool: Option<String>,
    /// The background Job a shell or program occurrence started (HS2-8J7ZRF). The Job
    /// record holds its output and outcome; restart recovery settles from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleRecord {
    pub schedule: CommandSchedule,
    /// The latest evaluated local date, not a UTC clock instant. A repeated DST hour
    /// therefore cannot evaluate the same occurrence twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_processed_date: Option<String>,
    /// Local `HH:mm` paired with `last_processed_date` for sub-day kinds (HS2-29V4ZG). The
    /// local civil slot, not an instant, is the cursor, so a DST fold cannot replay it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_processed_time: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<OccurrenceResult>,
}

impl OccurrenceResult {
    /// The durable occurrence key: `YYYY-MM-DD`, or `YYYY-MM-DDTHH:mm` for sub-day kinds.
    pub fn key(&self) -> String {
        occurrence_key(&self.occurrence_date, self.occurrence_time.as_deref())
    }

    pub fn delivery_due(&self, now_ms: i64) -> bool {
        match self.outcome {
            OccurrenceOutcome::DeliveryPending => true,
            // Until delivery failures carried stages, a saved retry might be for a
            // provider turn that already did work. Only known preparations may retry.
            OccurrenceOutcome::DeliveryFailed => {
                self.delivery_failure
                    .as_ref()
                    .is_some_and(|failure| failure.stage == CommandDeliveryStage::Preparation)
                    && self.delivery_retry.is_some_and(|retry| {
                        retry
                            .retry_after_ms
                            .is_some_and(|retry_at| now_ms >= retry_at)
                    })
            }
            _ => false,
        }
    }
}

impl ScheduleRecord {
    /// The sub-day cursor, when both halves are present and valid.
    pub fn sub_day_cursor(&self) -> Option<PrimitiveDateTime> {
        let date = parse_date(self.last_processed_date.as_deref()?).ok()?;
        let (hour, minute) = parse_local_time(self.last_processed_time.as_deref()?).ok()?;
        Some(date.with_time(Time::from_hms(hour, minute, 0).ok()?))
    }
}

pub fn occurrence_key(date: &str, time: Option<&str>) -> String {
    match time {
        Some(time) => format!("{date}T{time}"),
        None => date.to_owned(),
    }
}

pub fn format_local_time(time: Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

pub fn parse_date(raw: &str) -> Result<Date, String> {
    let mut parts = raw.split('-');
    let year = parts.next().and_then(|part| part.parse::<i32>().ok());
    let month = parts.next().and_then(|part| part.parse::<u8>().ok());
    let day = parts.next().and_then(|part| part.parse::<u8>().ok());
    if parts.next().is_some() || raw.len() != 10 {
        return Err(format!("invalid date '{raw}'; expected YYYY-MM-DD"));
    }
    Date::from_calendar_date(
        year.ok_or_else(|| format!("invalid date '{raw}'"))?,
        Month::try_from(month.ok_or_else(|| format!("invalid date '{raw}'"))?)
            .map_err(|_| format!("invalid date '{raw}'"))?,
        day.ok_or_else(|| format!("invalid date '{raw}'"))?,
    )
    .map_err(|_| format!("invalid date '{raw}'"))
}

/// The most days one date list may cover once its ranges are expanded: twenty years, the
/// span the occurrence scan covers (HS2-63NPWZ).
pub const MAX_LISTED_DAYS: usize = 366 * 20;

/// One date-list item (HS2-63NPWZ): a `YYYY-MM-DD` date, or an inclusive range written as
/// an ISO 8601 interval, `YYYY-MM-DD/YYYY-MM-DD`. Returns its first and last date. An
/// inverted range is an error naming the item.
pub fn parse_date_item(raw: &str) -> Result<(Date, Date), String> {
    let Some((from, to)) = raw.split_once('/') else {
        let date = parse_date(raw)?;
        return Ok((date, date));
    };
    let (from, to) = (parse_date(from)?, parse_date(to)?);
    if to < from {
        return Err(format!("date range '{raw}' ends before it starts"));
    }
    Ok((from, to))
}

/// Every date a list of dates and inclusive ranges covers (HS2-63NPWZ). Selected dates,
/// exclude dates and their validation share this one parser, so the server, the
/// scheduler and the CLI accept the same items. A list may cover at most
/// [`MAX_LISTED_DAYS`].
pub fn parse_date_list(values: &[String]) -> Result<std::collections::BTreeSet<Date>, String> {
    let mut dates = std::collections::BTreeSet::new();
    for value in values {
        let (from, to) = parse_date_item(value)?;
        let mut date = from;
        loop {
            dates.insert(date);
            if dates.len() > MAX_LISTED_DAYS {
                return Err(format!(
                    "a date list may cover at most {MAX_LISTED_DAYS} days; '{value}' goes past it"
                ));
            }
            match date.next_day() {
                Some(next) if next <= to => date = next,
                _ => break,
            }
        }
    }
    Ok(dates)
}

/// A day-of-month list (HS2-GRZ1MD), as the CLI and form write it: days and inclusive
/// ranges separated by commas, `1, 3-5`. Returns the sorted, distinct days. An error
/// names the bad item.
pub fn parse_day_list(raw: &str) -> Result<Vec<u8>, String> {
    let mut days = std::collections::BTreeSet::new();
    for item in raw.split(',').map(str::trim) {
        let day = |text: &str| {
            text.trim()
                .parse::<u8>()
                .ok()
                .filter(|day| (1..=31).contains(day))
                .ok_or_else(|| format!("'{item}' is not a day of the month (1 through 31)"))
        };
        let (from, to) = match item.split_once('-') {
            Some((from, to)) => (day(from)?, day(to)?),
            None => {
                let only = day(item)?;
                (only, only)
            }
        };
        if to < from {
            return Err(format!("day range '{item}' ends before it starts"));
        }
        days.extend(from..=to);
    }
    Ok(days.into_iter().collect())
}

pub fn parse_local_time(raw: &str) -> Result<(u8, u8), String> {
    let mut parts = raw.split(':');
    let hour = parts.next().and_then(|part| part.parse::<u8>().ok());
    let minute = parts.next().and_then(|part| part.parse::<u8>().ok());
    if parts.next().is_some()
        || raw.len() != 5
        || hour.is_none_or(|hour| hour > 23)
        || minute.is_none_or(|minute| minute > 59)
    {
        return Err(format!("invalid local time '{raw}'; expected HH:mm"));
    }
    Ok((hour.unwrap(), minute.unwrap()))
}

impl CommandSchedule {
    /// The effective action for this schedule given its command's action (HS2-17Y2EC).
    pub fn effective_action(&self, command_action: Option<ScheduleAction>) -> ScheduleAction {
        resolve_action(self.action, command_action)
    }

    /// The effective action for this schedule's command, of any kind (HS2-8J7ZRF).
    pub fn effective_action_for(
        &self,
        command: &crate::commands::CommandDefinition,
    ) -> ScheduleAction {
        resolve_action_for(command.kind, self.action, command.action)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.command_id.trim().is_empty() || self.command_id != self.command_id.trim() {
            return Err("schedule command_id must be non-empty and trimmed".into());
        }
        if self.time_zone.trim().is_empty() {
            return Err("schedule time_zone is required".into());
        }
        parse_local_time(&self.local_time)?;
        self.recurrence.validate()
    }
}

impl Recurrence {
    pub fn validate(&self) -> Result<(), String> {
        let date = self.date.as_deref().map(parse_date).transpose()?;
        let start = self.start_date.as_deref().map(parse_date).transpose()?;
        let end = self.end_date.as_deref().map(parse_date).transpose()?;
        if end.zip(start).is_some_and(|(end, start)| end < start) {
            return Err("end_date precedes start_date".into());
        }
        if self.count == Some(0) || self.count.is_some_and(|count| count > 1000) {
            return Err("count must be between 1 and 1000".into());
        }
        match self.kind {
            RecurrenceKind::Minutely => {
                if self.every.is_some_and(|every| {
                    !(MIN_INTERVAL_MINUTES..=MAX_INTERVAL_MINUTES).contains(&every)
                }) {
                    return Err(format!(
                        "minutely every must be between {MIN_INTERVAL_MINUTES} and {MAX_INTERVAL_MINUTES} minutes"
                    ));
                }
            }
            RecurrenceKind::Hourly => {
                if self
                    .every
                    .is_some_and(|every| !(1..=MAX_INTERVAL_HOURS).contains(&every))
                {
                    return Err(format!(
                        "hourly every must be between 1 and {MAX_INTERVAL_HOURS} hours"
                    ));
                }
            }
            _ => {
                if self.every == Some(0) || self.every.is_some_and(|every| every > 365) {
                    return Err("every must be between 1 and 365".into());
                }
            }
        }
        // Include dates stay single dates; they are no longer offered (HS2-VM4P2M).
        for value in &self.include_dates {
            parse_date(value)?;
        }
        parse_date_list(&self.dates)?;
        parse_date_list(&self.exclude_dates)?;
        if self.weekdays.iter().any(|day| !(1..=7).contains(day)) {
            return Err("weekdays must be Monday=1 through Sunday=7".into());
        }
        if let Some(rule) = &self.on {
            match rule {
                DayRule::DayOfMonth { day, days } => {
                    if day.is_some() == !days.is_empty() {
                        return Err("day_of_month needs a day or a list of days".into());
                    }
                    if day.iter().chain(days).any(|day| !(1..=31).contains(day)) {
                        return Err("day_of_month must be 1 through 31".into());
                    }
                }
                DayRule::WeekdayOrdinal { ordinal, weekday }
                    if !((-1..=5).contains(ordinal)
                        && *ordinal != 0
                        && (1..=7).contains(weekday)) =>
                {
                    return Err(
                        "weekday_ordinal needs an ordinal of 1..5 or -1 and weekday 1..7".into(),
                    );
                }
                _ => {}
            }
        }
        match self.kind {
            RecurrenceKind::Once if date.is_none() => Err("once requires date".into()),
            RecurrenceKind::Daily
            | RecurrenceKind::Weekly
            | RecurrenceKind::Monthly
            | RecurrenceKind::Yearly
            | RecurrenceKind::Minutely
            | RecurrenceKind::Hourly
                if start.is_none() || self.every.is_none() =>
            {
                Err("repeating schedule requires start_date and every".into())
            }
            RecurrenceKind::Weekly if self.weekdays.is_empty() => {
                Err("weekly requires weekdays".into())
            }
            RecurrenceKind::Monthly if self.on.is_none() => Err("monthly requires on".into()),
            RecurrenceKind::Yearly
                if self.on.is_none()
                    || self.month.is_none_or(|month| !(1..=12).contains(&month)) =>
            {
                Err("yearly requires month 1..12 and on".into())
            }
            RecurrenceKind::SelectedDates if self.dates.is_empty() => {
                Err("selected_dates requires dates".into())
            }
            _ => Ok(()),
        }
    }
}

pub fn from_settings(
    settings: &crate::Settings,
) -> Result<Vec<ScheduleRecord>, crate::SettingsError> {
    settings
        .get(SETTING, crate::Scope::Local)?
        .map(serde_json::from_value)
        .transpose()
        .map(|records| records.unwrap_or_default())
        .map_err(|source| crate::SettingsError::Invalid {
            key: SETTING.into(),
            source,
        })
}

/// The provenance tag prefix every AI command ticket carries (HS2-G5J2E7).
pub const COMMAND_TAG_PREFIX: &str = "hs2-command:";

pub fn command_tag(command_id: &str) -> String {
    format!("{COMMAND_TAG_PREFIX}{command_id}")
}

pub fn occurrence_tag(command_id: &str, date: &str) -> String {
    format!("hs2-occurrence:{command_id}:{date}")
}

/// The sub-day occurrence tag, `hs2-occurrence:<command>:<YYYY-MM-DD>t<HHmm>`. It stays
/// lowercase and colon-free after the date so case-folding providers keep it exact.
pub fn occurrence_tag_at(command_id: &str, date: &str, time: &str) -> String {
    format!(
        "hs2-occurrence:{command_id}:{date}t{}",
        time.replace(':', "")
    )
}

impl Recurrence {
    /// The sub-day step in minutes, or None for date-only kinds.
    pub fn interval_minutes(&self) -> Option<i64> {
        let every = i64::from(self.every?);
        match self.kind {
            RecurrenceKind::Minutely => Some(every),
            RecurrenceKind::Hourly => Some(every * 60),
            _ => None,
        }
    }
}

fn ceil_div(value: i64, divisor: i64) -> i64 {
    -((-value).div_euclid(divisor))
}

/// Enumerate local civil slots of a sub-day recurrence in `(after, through]` (HS2-29V4ZG).
///
/// Slots lie on the local wall-clock grid `start_date + local_time + k * interval`. A slot
/// before the anchor counts only on an include date; an exclude date drops every slot on
/// it; slots after `end_date` stop the sequence; `count` counts grid occurrences from the
/// first one. Time-zone resolution (gaps and folds) belongs to the host.
pub fn slots_through(
    recurrence: &Recurrence,
    local_time: &str,
    after: PrimitiveDateTime,
    through: PrimitiveDateTime,
    limit: usize,
) -> Result<Vec<PrimitiveDateTime>, String> {
    recurrence.validate()?;
    let step = recurrence
        .interval_minutes()
        .ok_or("slots_through requires a minutely or hourly recurrence")?
        * 60;
    if limit == 0 || through <= after {
        return Ok(Vec::new());
    }
    let (hour, minute) = parse_local_time(local_time)?;
    let anchor = parse_date(recurrence.start_date.as_deref().expect("validated start"))?
        .with_time(Time::from_hms(hour, minute, 0).map_err(|error| error.to_string())?);
    let end = recurrence.end_date.as_deref().map(parse_date).transpose()?;
    let parse_all = |values: &[String]| -> Result<std::collections::BTreeSet<Date>, String> {
        values.iter().map(|value| parse_date(value)).collect()
    };
    let include = parse_all(&recurrence.include_dates)?;
    let exclude = parse_date_list(&recurrence.exclude_dates)?;
    let first = include
        .first()
        .map_or(anchor, |date| date.midnight().min(anchor));
    // Counting needs every earlier occurrence; otherwise start at the window.
    let lower = if recurrence.count.is_some() {
        first
    } else {
        first.max(after)
    };
    let slot_at = |k: i64| anchor.checked_add(time::Duration::seconds(k * step));
    let index_at_or_after =
        |instant: PrimitiveDateTime| ceil_div((instant - anchor).whole_seconds(), step);
    let mut k = index_at_or_after(lower);
    let mut ordinal = 0usize;
    let mut result = Vec::new();
    while let Some(slot) = slot_at(k) {
        if slot > through || end.is_some_and(|end| slot.date() > end) {
            break;
        }
        let date = slot.date();
        if exclude.contains(&date) {
            let Some(next_day) = date.next_day() else {
                break;
            };
            k = index_at_or_after(next_day.midnight());
            continue;
        }
        if slot < anchor && !include.contains(&date) {
            let next = include
                .range(date.next_day().unwrap_or(Date::MAX)..)
                .next()
                .map_or(anchor, |next| next.midnight().min(anchor));
            k = index_at_or_after(next);
            continue;
        }
        ordinal += 1;
        if slot > after {
            result.push(slot);
            if result.len() == limit {
                break;
            }
        }
        if recurrence
            .count
            .is_some_and(|count| ordinal >= usize::from(count))
        {
            break;
        }
        k += 1;
    }
    Ok(result)
}

/// Enumerate local calendar dates in a bounded window. Wall-clock conversion belongs to
/// the host, so a DST fold cannot produce a second calendar occurrence (HS2-G5J2E7).
pub fn dates_through(
    recurrence: &Recurrence,
    after: Date,
    through: Date,
    limit: usize,
) -> Result<Vec<Date>, String> {
    recurrence.validate()?;
    if recurrence.kind.is_sub_day() {
        return Err("sub-day recurrences enumerate slots, not dates".into());
    }
    if limit == 0 || through <= after {
        return Ok(Vec::new());
    }
    let start = recurrence
        .start_date
        .as_deref()
        .map(parse_date)
        .transpose()?;
    let end = recurrence.end_date.as_deref().map(parse_date).transpose()?;
    let include: std::collections::HashSet<Date> = recurrence
        .include_dates
        .iter()
        .map(|date| parse_date(date))
        .collect::<Result<_, _>>()?;
    let exclude = parse_date_list(&recurrence.exclude_dates)?;
    let selected = parse_date_list(&recurrence.dates)?;
    let once = recurrence.date.as_deref().map(parse_date).transpose()?;
    let mut result = Vec::new();
    let mut ordinal = 0usize;
    let base_first = match recurrence.kind {
        RecurrenceKind::Once => once.expect("validated once date"),
        RecurrenceKind::SelectedDates => *selected.first().expect("validated dates"),
        _ => start.expect("validated start date"),
    };
    let first = include
        .iter()
        .min()
        .copied()
        .map_or(base_first, |date| date.min(base_first));
    let mut date = first;
    // A twenty-year scan bounds malicious inputs while covering ordinary calendar
    // recurrence and host-offline recovery. The caller can continue from the last date.
    let scan_end = through.min(
        first
            .checked_add(time::Duration::days(366 * 20))
            .unwrap_or(Date::MAX),
    );
    while date <= scan_end {
        let base = match recurrence.kind {
            RecurrenceKind::Once => Some(date) == once,
            RecurrenceKind::SelectedDates => selected.contains(&date),
            RecurrenceKind::Daily => {
                date >= start.unwrap()
                    && (date.to_julian_day() - start.unwrap().to_julian_day())
                        % i32::from(recurrence.every.unwrap())
                        == 0
            }
            RecurrenceKind::Weekly => {
                let anchor = start.unwrap();
                let week =
                    date.to_julian_day() - i32::from(date.weekday().number_from_monday()) + 1;
                let anchor_week =
                    anchor.to_julian_day() - i32::from(anchor.weekday().number_from_monday()) + 1;
                date >= anchor
                    && (week - anchor_week) / 7 % i32::from(recurrence.every.unwrap()) == 0
                    && recurrence
                        .weekdays
                        .contains(&date.weekday().number_from_monday())
            }
            RecurrenceKind::Monthly => {
                let anchor = start.unwrap();
                let months = (date.year() - anchor.year()) * 12 + i32::from(date.month() as u8)
                    - i32::from(anchor.month() as u8);
                date >= anchor
                    && months % i32::from(recurrence.every.unwrap()) == 0
                    && matches_day_rule(date, recurrence.on.as_ref().unwrap())
            }
            RecurrenceKind::Yearly => {
                let anchor = start.unwrap();
                date >= anchor
                    && (date.year() - anchor.year()) % i32::from(recurrence.every.unwrap()) == 0
                    && date.month() as u8 == recurrence.month.unwrap()
                    && matches_day_rule(date, recurrence.on.as_ref().unwrap())
            }
            // Rejected above; sub-day kinds use `slots_through`.
            RecurrenceKind::Minutely | RecurrenceKind::Hourly => false,
        };
        if (base || include.contains(&date))
            && !exclude.contains(&date)
            && end.is_none_or(|end| date <= end)
        {
            ordinal += 1;
            if date > after {
                result.push(date);
                if result.len() == limit {
                    break;
                }
            }
            if recurrence
                .count
                .is_some_and(|count| ordinal >= usize::from(count))
            {
                break;
            }
        }
        let Some(tomorrow) = date.next_day() else {
            break;
        };
        date = tomorrow;
    }
    Ok(result)
}

fn matches_day_rule(date: Date, rule: &DayRule) -> bool {
    match rule {
        DayRule::DayOfMonth { day, days } => *day == Some(date.day()) || days.contains(&date.day()),
        DayRule::LastDay => date
            .next_day()
            .is_some_and(|next| next.month() != date.month()),
        DayRule::WeekdayOrdinal { ordinal, weekday } => {
            if date.weekday().number_from_monday() != *weekday {
                return false;
            }
            if *ordinal == -1 {
                date.checked_add(time::Duration::days(7))
                    .is_some_and(|next| next.month() != date.month())
            } else {
                (date.day() - 1) / 7 + 1 == *ordinal as u8
            }
        }
    }
}

/// HS2-KXKA7X: the host half of a recurrence, shared by command schedules and
/// orchestration triggers: a recurrence in a time zone at a local time, resolved to
/// instants. A DST gap advances to the first valid minute; a fold runs once, at its
/// first instant; a sub-day slot in a gap is covered by the next slot when that one
/// resolves at or before it. The occurrence key (`YYYY-MM-DD`, or `YYYY-MM-DDTHH:mm`
/// for sub-day kinds) is the occurrence's identity, never the instant.
pub mod zoned {
    use super::{
        Recurrence, dates_through, format_local_time, occurrence_key, parse_local_time,
        slots_through,
    };
    use jiff::{
        Timestamp, civil,
        tz::{AmbiguousOffset, TimeZone},
    };
    use time::{Date, Duration, PrimitiveDateTime, Time};

    /// A recurrence at a local time in a named time zone.
    #[derive(Debug, Clone, Copy)]
    pub struct Zoned<'a> {
        pub time_zone: &'a str,
        pub local_time: &'a str,
        pub recurrence: &'a Recurrence,
    }

    /// One occurrence: its key and the instant it runs.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Occurrence {
        pub key: String,
        pub instant: Timestamp,
    }

    /// Folds and offset changes are at most a few hours; a three-hour margin keeps the
    /// current slot in view on both sides of a transition.
    pub const SUB_DAY_MARGIN: Duration = Duration::hours(3);

    fn text(error: impl ToString) -> String {
        error.to_string()
    }

    /// HS2-NS1B5Q: a schedule's zone name resolves against the bundled database.
    pub fn zone(name: &str) -> Result<TimeZone, String> {
        crate::zone_database::named(name).map_err(text)
    }

    /// Resolve one local civil minute: a gap advances to the first valid minute
    /// (reported as `true`), and a fold chooses its first occurrence.
    pub fn local_instant(
        zone: &TimeZone,
        local: PrimitiveDateTime,
    ) -> Result<(Timestamp, bool), String> {
        for step in 0..=1440 {
            let candidate = local
                .checked_add(Duration::minutes(step))
                .ok_or("local time overflow")?;
            let date = candidate.date();
            let time = candidate.time();
            let civil = civil::DateTime::new(
                date.year() as i16,
                date.month() as u8 as i8,
                date.day() as i8,
                time.hour() as i8,
                time.minute() as i8,
                0,
                0,
            )
            .map_err(text)?;
            let ambiguous = zone.to_ambiguous_timestamp(civil);
            if !matches!(ambiguous.offset(), AmbiguousOffset::Gap { .. }) {
                return ambiguous
                    .earlier()
                    .map(|instant| (instant, step > 0))
                    .map_err(text);
            }
        }
        Err("no valid local minute within a day".into())
    }

    /// The local date and time at `now`.
    pub fn local_now(zone: &TimeZone, now: Timestamp) -> Result<PrimitiveDateTime, String> {
        let local = zone.to_datetime(now);
        let date = Date::from_calendar_date(
            i32::from(local.year()),
            time::Month::try_from(local.month() as u8).map_err(text)?,
            local.day() as u8,
        )
        .map_err(text)?;
        let time = Time::from_hms(
            local.hour() as u8,
            local.minute() as u8,
            local.second() as u8,
        )
        .map_err(text)?;
        Ok(date.with_time(time))
    }

    /// The local calendar date at `now`.
    pub fn local_date(zone: &TimeZone, now: Timestamp) -> Result<Date, String> {
        local_now(zone, now).map(|local| local.date())
    }

    impl Zoned<'_> {
        /// The instant of a date-kind occurrence on `date`.
        pub fn date_instant(&self, date: Date) -> Result<Timestamp, String> {
            let zone = zone(self.time_zone)?;
            let (hour, minute) = parse_local_time(self.local_time)?;
            let local = date.with_time(Time::from_hms(hour, minute, 0).map_err(text)?);
            local_instant(&zone, local).map(|(instant, _)| instant)
        }

        /// Sub-day slots in `(after, through]` resolved to instants (see the module).
        pub fn sub_day_instants(
            &self,
            zone: &TimeZone,
            after: PrimitiveDateTime,
            through: PrimitiveDateTime,
            limit: usize,
        ) -> Result<Vec<(PrimitiveDateTime, Timestamp)>, String> {
            let slots = slots_through(self.recurrence, self.local_time, after, through, limit + 1)?;
            let resolved = slots
                .iter()
                .map(|slot| local_instant(zone, *slot))
                .collect::<Result<Vec<_>, _>>()?;
            let full = slots.len() == limit + 1;
            let mut result = Vec::new();
            for (index, (slot, (instant, gap))) in slots.iter().zip(&resolved).enumerate() {
                let next = resolved.get(index + 1).map(|(instant, _)| *instant);
                if next.is_none() && full {
                    // The lookahead slot only decides its predecessor.
                    break;
                }
                if *gap && next.is_some_and(|next| next <= *instant) {
                    continue;
                }
                result.push((*slot, *instant));
            }
            Ok(result)
        }

        /// The next `count` sub-day slots after `now`.
        pub fn next_sub_day_instants(
            &self,
            now: Timestamp,
            count: usize,
        ) -> Result<Vec<(PrimitiveDateTime, Timestamp)>, String> {
            let zone = zone(self.time_zone)?;
            let local = local_now(&zone, now)?;
            let after = local.saturating_sub(SUB_DAY_MARGIN);
            let through = local.saturating_add(Duration::days(366 * 20));
            // Three hours at the five-minute floor is 36 slots before `now`.
            let limit = 40 + count;
            Ok(self
                .sub_day_instants(&zone, after, through, limit)?
                .into_iter()
                .filter(|(_, instant)| *instant > now)
                .take(count)
                .collect())
        }

        /// The next `count` occurrences after `now`, of either kind.
        pub fn next(&self, now: Timestamp, count: usize) -> Result<Vec<Occurrence>, String> {
            if count == 0 {
                return Ok(Vec::new());
            }
            if self.recurrence.kind.is_sub_day() {
                return Ok(self
                    .next_sub_day_instants(now, count)?
                    .into_iter()
                    .map(|(slot, instant)| Occurrence {
                        key: slot_key(slot),
                        instant,
                    })
                    .collect());
            }
            let zone = zone(self.time_zone)?;
            let after = local_date(&zone, now)?
                .previous_day()
                .ok_or("local date is outside supported range")?;
            let through = after
                .checked_add(Duration::days(366 * 20))
                .unwrap_or(Date::MAX);
            let mut found = Vec::new();
            for date in dates_through(self.recurrence, after, through, count + 5)? {
                let instant = self.date_instant(date)?;
                if instant > now {
                    found.push(Occurrence {
                        key: occurrence_key(&date.to_string(), None),
                        instant,
                    });
                    if found.len() == count {
                        break;
                    }
                }
            }
            Ok(found)
        }

        /// The occurrences whose instant lies in `(after, through]`, oldest first, at
        /// most `limit`. A long window (a machine that was off) is clipped to its last
        /// two days for sub-day kinds and its last year for date kinds, which is all a
        /// caller that coalesces missed occurrences into the latest one needs.
        pub fn between(
            &self,
            after: Timestamp,
            through: Timestamp,
            limit: usize,
        ) -> Result<Vec<Occurrence>, String> {
            if through <= after || limit == 0 {
                return Ok(Vec::new());
            }
            let zone = zone(self.time_zone)?;
            // Sub-day kinds look back two days (at most 576 slots at the five-minute
            // floor); date kinds a year and a day, so a yearly occurrence missed while
            // the machine was off still runs once on return.
            let window = if self.recurrence.kind.is_sub_day() {
                48
            } else {
                24 * 367
            };
            let earliest = through
                .checked_sub(jiff::SignedDuration::from_hours(window))
                .map_err(text)?;
            let after = after.max(earliest);
            let local_through = local_now(&zone, through)?;
            let local_after = local_now(&zone, after)?;
            let mut found = Vec::new();
            if self.recurrence.kind.is_sub_day() {
                for (slot, instant) in self.sub_day_instants(
                    &zone,
                    local_after.saturating_sub(SUB_DAY_MARGIN),
                    local_through.saturating_add(SUB_DAY_MARGIN),
                    2048,
                )? {
                    if instant > after && instant <= through {
                        found.push(Occurrence {
                            key: slot_key(slot),
                            instant,
                        });
                    }
                }
            } else {
                let start = local_after
                    .date()
                    .previous_day()
                    .unwrap_or(local_after.date());
                let end = local_through
                    .date()
                    .next_day()
                    .unwrap_or(local_through.date());
                for date in dates_through(self.recurrence, start, end, 400)? {
                    let instant = self.date_instant(date)?;
                    if instant > after && instant <= through {
                        found.push(Occurrence {
                            key: occurrence_key(&date.to_string(), None),
                            instant,
                        });
                    }
                }
            }
            found.sort_by_key(|occurrence| occurrence.instant);
            found.dedup_by(|a, b| a.key == b.key);
            if found.len() > limit {
                found.drain(..found.len() - limit);
            }
            Ok(found)
        }
    }

    fn slot_key(slot: PrimitiveDateTime) -> String {
        occurrence_key(
            &slot.date().to_string(),
            Some(&format_local_time(slot.time())),
        )
    }
}

/// HS2-ZYWCKS: saving a schedule, shared by the server's `PUT` route and the CLI's
/// server-less fallback, so both accept the same schedules and keep the same cursors.
pub mod saving {
    use super::zoned::{Zoned, local_date, local_now};
    use super::{CommandSchedule, RecurrenceKind, ScheduleRecord, format_local_time, parse_date};
    use jiff::{Timestamp, tz::TimeZone};

    /// Check `schedule` as a save does: its rules, a known time zone, and a one-time date
    /// that is not already past.
    pub fn check(schedule: &CommandSchedule, now: Timestamp) -> Result<TimeZone, String> {
        schedule.validate()?;
        let zone =
            crate::zone_database::named(&schedule.time_zone).map_err(|error| error.to_string())?;
        if zone.is_unknown() {
            return Err("unknown time zone".into());
        }
        if schedule.recurrence.kind == RecurrenceKind::Once {
            let date = parse_date(
                schedule
                    .recurrence
                    .date
                    .as_deref()
                    .expect("validated once date"),
            )?;
            if date < local_date(&zone, now)? {
                return Err("one-time schedule date is already past".into());
            }
        }
        Ok(zone)
    }

    /// `records` with `schedule` saved: a new record, or the command's existing one
    /// replaced. A new schedule, or a changed rule, starts its cursor now: date kinds
    /// from yesterday's local date, sub-day kinds after the current local minute, so
    /// nothing already past is backfilled (HS2-29V4ZG). Editing anything else keeps the
    /// cursor and history. Returns the new list and the saved record.
    pub fn upsert(
        records: &[ScheduleRecord],
        schedule: CommandSchedule,
        now: Timestamp,
    ) -> Result<(Vec<ScheduleRecord>, ScheduleRecord), String> {
        let zone = check(&schedule, now)?;
        let (initial_date, initial_time) = if schedule.recurrence.kind.is_sub_day() {
            let local = local_now(&zone, now)?;
            (
                local.date().to_string(),
                Some(format_local_time(local.time())),
            )
        } else {
            let yesterday = local_date(&zone, now)?
                .previous_day()
                .ok_or("local date is outside supported range")?;
            (yesterday.to_string(), None)
        };
        let mut next = records.to_vec();
        let record = if let Some(existing) = next
            .iter_mut()
            .find(|record| record.schedule.command_id == schedule.command_id)
        {
            if existing.schedule.recurrence != schedule.recurrence
                || existing.schedule.local_time != schedule.local_time
                || existing.schedule.time_zone != schedule.time_zone
            {
                existing.last_processed_date = Some(initial_date);
                existing.last_processed_time = initial_time;
            }
            existing.schedule = schedule;
            existing.clone()
        } else {
            let record = ScheduleRecord {
                schedule,
                last_processed_date: Some(initial_date),
                last_processed_time: initial_time,
                history: Vec::new(),
            };
            next.push(record.clone());
            record
        };
        Ok((next, record))
    }

    /// The next `count` run instants of a schedule after `now`; none while paused.
    pub fn next_runs(
        schedule: &CommandSchedule,
        now: Timestamp,
        count: usize,
    ) -> Result<Vec<Timestamp>, String> {
        if schedule.paused {
            return Ok(Vec::new());
        }
        let zoned = Zoned {
            time_zone: &schedule.time_zone,
            local_time: &schedule.local_time,
            recurrence: &schedule.recurrence,
        };
        Ok(zoned
            .next(now, count)?
            .into_iter()
            .map(|occurrence| occurrence.instant)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recurrence(kind: RecurrenceKind, start: &str) -> Recurrence {
        Recurrence {
            kind,
            date: None,
            start_date: Some(start.into()),
            every: Some(1),
            weekdays: Vec::new(),
            on: None,
            month: None,
            dates: Vec::new(),
            end_date: None,
            count: None,
            include_dates: Vec::new(),
            exclude_dates: Vec::new(),
        }
    }

    #[test]
    fn hs2_g5j2e7_monthly_ordinal_and_yearly_full_week_dates() {
        let mut monthly = recurrence(RecurrenceKind::Monthly, "2026-11-24");
        monthly.on = Some(DayRule::WeekdayOrdinal {
            ordinal: 1,
            weekday: 2,
        });
        let dates = dates_through(
            &monthly,
            parse_date("2026-11-24").unwrap(),
            parse_date("2027-02-28").unwrap(),
            3,
        )
        .unwrap();
        assert_eq!(
            dates.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["2026-12-01", "2027-01-05", "2027-02-02"]
        );
        let mut yearly = recurrence(RecurrenceKind::Yearly, "2026-11-24");
        yearly.month = Some(2);
        yearly.on = Some(DayRule::WeekdayOrdinal {
            ordinal: 3,
            weekday: 1,
        });
        let dates = dates_through(
            &yearly,
            parse_date("2026-11-24").unwrap(),
            parse_date("2029-12-31").unwrap(),
            3,
        )
        .unwrap();
        // The third full Monday-to-Sunday week starts at the third Monday.
        assert_eq!(
            dates.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["2027-02-15", "2028-02-21", "2029-02-19"]
        );
    }

    #[test]
    fn hs2_17y2ec_resolves_override_then_command_then_ticket_only() {
        use ScheduleAction::*;
        assert_eq!(resolve_action(None, None), CreateTicket);
        assert_eq!(resolve_action(None, Some(NewAiSession)), NewAiSession);
        assert_eq!(
            resolve_action(Some(CreateTicket), Some(ReuseOrNewAiSession)),
            CreateTicket
        );
        assert_eq!(
            resolve_action(Some(ReuseOrNewAiSession), None),
            ReuseOrNewAiSession
        );
    }

    #[test]
    fn hs2_8j7zrf_shell_and_program_schedules_run_unless_ticket_only() {
        use crate::commands::CommandKind::{Ai, Program, Shell};
        use ScheduleAction::*;
        for kind in [Shell, Program] {
            assert_eq!(resolve_action_for(kind, None, None), RunCommand);
            // A stray AI default on a non-AI definition never leaks into its schedule.
            assert_eq!(
                resolve_action_for(kind, None, Some(NewAiSession)),
                RunCommand
            );
            assert_eq!(
                resolve_action_for(kind, Some(CreateTicket), None),
                CreateTicket
            );
            assert!(check_action(kind, None).is_ok());
            assert!(check_action(kind, Some(RunCommand)).is_ok());
            assert!(check_action(kind, Some(CreateTicket)).is_ok());
            assert!(check_action(kind, Some(NewAiSession)).is_err());
            assert!(check_action(kind, Some(ReuseOrNewAiSession)).is_err());
        }
        assert_eq!(resolve_action_for(Ai, None, None), CreateTicket);
        assert_eq!(
            resolve_action_for(Ai, None, Some(NewAiSession)),
            NewAiSession
        );
        assert!(check_action(Ai, Some(RunCommand)).is_err());
        assert!(check_action(Ai, Some(NewAiSession)).is_ok());
        assert!(!RunCommand.is_ai_session() && NewAiSession.is_ai_session());
        assert_eq!(serde_json::to_value(RunCommand).unwrap(), "run_command");
        // An occurrence written before HS2-8J7ZRF has no Job id and keeps its shape.
        let item: OccurrenceResult = serde_json::from_value(serde_json::json!({
            "occurrence_date": "2026-12-01", "outcome": "delivery_pending"
        }))
        .unwrap();
        assert_eq!(item.job_id, None);
        assert!(serde_json::to_value(&item).unwrap().get("job_id").is_none());
    }

    #[test]
    fn hs2_17y2ec_legacy_schedule_keeps_stored_action_as_override() {
        // A record written before HS2-17Y2EC, when `action` was required.
        let legacy = serde_json::json!({
            "schedule": {
                "command_id": "daily",
                "time_zone": "UTC",
                "local_time": "09:00",
                "action": "new_ai_session",
                "paused": false,
                "recurrence": {"kind": "once", "date": "2026-12-01"}
            },
            "last_processed_date": "2026-11-30"
        });
        let record: ScheduleRecord = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(record.schedule.action, Some(ScheduleAction::NewAiSession));
        // A command default never replaces the migrated explicit choice.
        assert_eq!(
            record
                .schedule
                .effective_action(Some(ScheduleAction::CreateTicket)),
            ScheduleAction::NewAiSession
        );
        // It round-trips unchanged, so loading never rewrites the stored action.
        assert_eq!(serde_json::to_value(&record).unwrap(), legacy);
        // An inheriting schedule omits the field and follows its command.
        let mut inherit = record.schedule.clone();
        inherit.action = None;
        let value = serde_json::to_value(&inherit).unwrap();
        assert!(value.get("action").is_none());
        let parsed: CommandSchedule = serde_json::from_value(value).unwrap();
        assert_eq!(
            parsed.effective_action(Some(ScheduleAction::ReuseOrNewAiSession)),
            ScheduleAction::ReuseOrNewAiSession
        );
        assert_eq!(parsed.effective_action(None), ScheduleAction::CreateTicket);
        // Unknown action names still fail closed.
        let mut bad = legacy;
        bad["schedule"]["action"] = "run_everything".into();
        assert!(serde_json::from_value::<ScheduleRecord>(bad).is_err());
    }

    #[test]
    fn hs2_g5j2e7_missing_days_bounds_and_exceptions() {
        let mut monthly = recurrence(RecurrenceKind::Monthly, "2026-01-31");
        monthly.on = Some(DayRule::DayOfMonth {
            day: Some(31),
            days: Vec::new(),
        });
        monthly.end_date = Some("2026-05-31".into());
        monthly.exclude_dates.push("2026-03-31".into());
        monthly.include_dates.push("2026-04-30".into());
        let dates = dates_through(
            &monthly,
            parse_date("2026-01-30").unwrap(),
            parse_date("2026-12-31").unwrap(),
            10,
        )
        .unwrap();
        assert_eq!(
            dates.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["2026-01-31", "2026-04-30", "2026-05-31"]
        );
    }

    fn at(raw: &str) -> PrimitiveDateTime {
        let (date, time) = raw.split_once('T').unwrap();
        let (hour, minute) = parse_local_time(time).unwrap();
        parse_date(date)
            .unwrap()
            .with_time(Time::from_hms(hour, minute, 0).unwrap())
    }

    fn render(slots: &[PrimitiveDateTime]) -> Vec<String> {
        slots
            .iter()
            .map(|slot| {
                occurrence_key(
                    &slot.date().to_string(),
                    Some(&format_local_time(slot.time())),
                )
            })
            .collect()
    }

    #[test]
    fn hs2_29v4zg_hourly_and_minutely_slots_follow_the_wall_clock_anchor() {
        let mut hourly = recurrence(RecurrenceKind::Hourly, "2026-11-25");
        hourly.every = Some(5);
        let slots = slots_through(
            &hourly,
            "21:30",
            at("2026-11-25T00:00"),
            at("2026-11-27T00:00"),
            4,
        )
        .unwrap();
        // Continuous across midnight from the anchor, never before it.
        assert_eq!(
            render(&slots),
            [
                "2026-11-25T21:30",
                "2026-11-26T02:30",
                "2026-11-26T07:30",
                "2026-11-26T12:30"
            ]
        );
        let mut minutely = recurrence(RecurrenceKind::Minutely, "2026-11-25");
        minutely.every = Some(15);
        // `after` is exclusive; a slot exactly at `after` is already processed.
        let slots = slots_through(
            &minutely,
            "09:00",
            at("2026-11-25T09:15"),
            at("2026-11-25T10:00"),
            10,
        )
        .unwrap();
        assert_eq!(
            render(&slots),
            ["2026-11-25T09:30", "2026-11-25T09:45", "2026-11-25T10:00"]
        );
        // A window far after the anchor jumps straight to it.
        let slots = slots_through(
            &minutely,
            "09:00",
            at("2030-01-01T00:07"),
            at("2030-01-02T00:00"),
            1,
        )
        .unwrap();
        assert_eq!(render(&slots), ["2030-01-01T00:15"]);
    }

    #[test]
    fn hs2_29v4zg_end_count_include_and_exclude_bound_sub_day_slots() {
        let mut hourly = recurrence(RecurrenceKind::Hourly, "2026-11-25");
        hourly.every = Some(12);
        hourly.end_date = Some("2026-11-28".into());
        hourly.exclude_dates.push("2026-11-26".into());
        hourly.include_dates.push("2026-11-24".into());
        let slots = slots_through(
            &hourly,
            "06:00",
            at("2026-11-20T00:00"),
            at("2026-12-31T00:00"),
            100,
        )
        .unwrap();
        assert_eq!(
            render(&slots),
            [
                // The include date admits grid slots before the anchor.
                "2026-11-24T06:00",
                "2026-11-24T18:00",
                "2026-11-25T06:00",
                "2026-11-25T18:00",
                // 2026-11-26 is excluded; the end date is inclusive.
                "2026-11-27T06:00",
                "2026-11-27T18:00",
                "2026-11-28T06:00",
                "2026-11-28T18:00"
            ]
        );
        hourly.count = Some(3);
        // Count includes occurrences before the window, so only the third remains.
        let slots = slots_through(
            &hourly,
            "06:00",
            at("2026-11-25T00:00"),
            at("2026-12-31T00:00"),
            100,
        )
        .unwrap();
        assert_eq!(render(&slots), ["2026-11-25T06:00"]);
        let slots = slots_through(
            &hourly,
            "06:00",
            at("2026-11-25T06:00"),
            at("2026-12-31T00:00"),
            100,
        )
        .unwrap();
        assert!(slots.is_empty());
    }

    fn day(raw: &str) -> Date {
        parse_date(raw).unwrap()
    }

    fn rendered(dates: &[Date]) -> Vec<String> {
        dates.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn hs2_grz1md_day_lists_parse_days_and_ranges() {
        assert_eq!(parse_day_list("1,3-5").unwrap(), [1, 3, 4, 5]);
        assert_eq!(parse_day_list(" 31 , 1 - 2, 2 ").unwrap(), [1, 2, 31]);
        assert_eq!(parse_day_list("15").unwrap(), [15]);
        for (bad, item) in [
            ("0", "'0'"),
            ("32", "'32'"),
            ("1,,3", "''"),
            ("x", "'x'"),
            ("3-", "'3-'"),
            ("1-2-3", "'1-2-3'"),
        ] {
            let error = parse_day_list(bad).unwrap_err();
            assert!(error.contains(item), "{bad}: {error}");
        }
        assert!(
            parse_day_list("5-3")
                .unwrap_err()
                .contains("'5-3' ends before it starts")
        );
    }

    #[test]
    fn hs2_grz1md_several_days_of_month_run_monthly_and_yearly() {
        let mut monthly = recurrence(RecurrenceKind::Monthly, "2027-01-01");
        monthly.on = Some(DayRule::DayOfMonth {
            day: None,
            days: vec![1, 3, 4, 5, 30],
        });
        let dates = dates_through(&monthly, day("2026-12-31"), day("2027-04-01"), 12).unwrap();
        // February has no 30th; it is skipped as a single 30 would be.
        assert_eq!(
            rendered(&dates),
            [
                "2027-01-01",
                "2027-01-03",
                "2027-01-04",
                "2027-01-05",
                "2027-01-30",
                "2027-02-01",
                "2027-02-03",
                "2027-02-04",
                "2027-02-05",
                "2027-03-01",
                "2027-03-03",
                "2027-03-04"
            ]
        );
        let mut yearly = recurrence(RecurrenceKind::Yearly, "2027-01-01");
        yearly.month = Some(2);
        yearly.on = Some(DayRule::DayOfMonth {
            day: None,
            days: vec![28, 29],
        });
        let dates = dates_through(&yearly, day("2026-12-31"), day("2029-01-01"), 4).unwrap();
        assert_eq!(rendered(&dates), ["2027-02-28", "2028-02-28", "2028-02-29"]);
        // The single-day form saved before HS2-GRZ1MD still reads, and writes back unchanged.
        let legacy: DayRule = serde_json::from_str(r#"{"kind":"day_of_month","day":15}"#).unwrap();
        assert_eq!(
            legacy,
            DayRule::DayOfMonth {
                day: Some(15),
                days: Vec::new()
            }
        );
        assert_eq!(
            serde_json::to_string(&legacy).unwrap(),
            r#"{"kind":"day_of_month","day":15}"#
        );
        assert_eq!(
            serde_json::to_string(&DayRule::DayOfMonth {
                day: None,
                days: vec![1, 3]
            })
            .unwrap(),
            r#"{"kind":"day_of_month","days":[1,3]}"#
        );
        // Neither, both, empty and out-of-range lists are refused.
        for (day, days) in [
            (None, vec![]),
            (Some(1), vec![2]),
            (None, vec![0]),
            (None, vec![32]),
        ] {
            monthly.on = Some(DayRule::DayOfMonth { day, days });
            assert!(monthly.validate().is_err());
        }
    }

    #[test]
    fn hs2_63npwz_date_lists_parse_single_dates_and_inclusive_ranges() {
        assert_eq!(
            parse_date_item("2027-01-05").unwrap(),
            (day("2027-01-05"), day("2027-01-05"))
        );
        assert_eq!(
            parse_date_item("2027-01-30/2027-02-02").unwrap(),
            (day("2027-01-30"), day("2027-02-02"))
        );
        // A one-day range is the same as the date.
        assert_eq!(
            parse_date_item("2027-01-05/2027-01-05").unwrap(),
            (day("2027-01-05"), day("2027-01-05"))
        );
        let list = parse_date_list(&[
            "2027-02-10".into(),
            "2027-01-30/2027-02-02".into(),
            "2027-02-01".into(),
        ])
        .unwrap();
        assert_eq!(
            list.iter().map(ToString::to_string).collect::<Vec<_>>(),
            [
                "2027-01-30",
                "2027-01-31",
                "2027-02-01",
                "2027-02-02",
                "2027-02-10"
            ]
        );
        // Leap day inside a range.
        assert_eq!(
            parse_date_list(&["2028-02-28/2028-03-01".into()])
                .unwrap()
                .len(),
            3
        );
        assert!(parse_date_list(&[]).unwrap().is_empty());
        // Errors name the bad item.
        let inverted = parse_date_item("2027-02-02/2027-01-30").unwrap_err();
        assert!(
            inverted.contains("'2027-02-02/2027-01-30' ends before it starts"),
            "{inverted}"
        );
        for malformed in [
            "2027-1-5",
            "2027-01-30/",
            "/2027-01-30",
            "2027-01-30/2027-02-30",
            "2027-01-30 - 2027-02-02",
            "2027-01-30/2027-02-02/2027-03-01",
            "soon",
        ] {
            let error = parse_date_item(malformed).unwrap_err();
            assert!(error.contains("invalid date"), "{malformed}: {error}");
        }
        // A list may cover twenty years at most.
        let error = parse_date_list(&["2000-01-01/2030-01-01".into()]).unwrap_err();
        assert!(error.contains("at most 7320 days"), "{error}");
        parse_date_list(&["2000-01-01/2020-01-14".into()]).unwrap();
    }

    #[test]
    fn hs2_63npwz_ranges_select_and_exclude_occurrences() {
        let mut selected = recurrence(RecurrenceKind::SelectedDates, "2027-01-01");
        selected.start_date = None;
        selected.every = None;
        selected.dates = vec!["2027-02-10".into(), "2027-01-30/2027-02-02".into()];
        selected.validate().unwrap();
        let dates = dates_through(&selected, day("2027-01-01"), day("2027-03-01"), 10).unwrap();
        assert_eq!(
            rendered(&dates),
            [
                "2027-01-30",
                "2027-01-31",
                "2027-02-01",
                "2027-02-02",
                "2027-02-10"
            ]
        );
        let mut daily = recurrence(RecurrenceKind::Daily, "2027-01-01");
        daily.exclude_dates = vec!["2027-01-03/2027-01-05".into(), "2027-01-07".into()];
        let dates = dates_through(&daily, day("2026-12-31"), day("2027-03-01"), 4).unwrap();
        assert_eq!(
            rendered(&dates),
            ["2027-01-01", "2027-01-02", "2027-01-06", "2027-01-08"]
        );
        let mut hourly = recurrence(RecurrenceKind::Hourly, "2027-01-01");
        hourly.every = Some(12);
        hourly.exclude_dates = vec!["2027-01-02/2027-01-03".into()];
        let slots = slots_through(
            &hourly,
            "06:00",
            at("2026-12-31T00:00"),
            at("2027-02-01T00:00"),
            3,
        )
        .unwrap();
        assert_eq!(
            render(&slots),
            ["2027-01-01T06:00", "2027-01-01T18:00", "2027-01-04T06:00"]
        );
        // Validation refuses a bad item in either list; include dates stay single dates.
        daily.exclude_dates = vec!["2027-01-05/2027-01-03".into()];
        assert!(
            daily
                .validate()
                .unwrap_err()
                .contains("ends before it starts")
        );
        selected.dates = vec!["2027-02-30".into()];
        assert!(selected.validate().unwrap_err().contains("invalid date"));
        daily.exclude_dates.clear();
        daily.include_dates = vec!["2027-01-03/2027-01-05".into()];
        assert!(daily.validate().is_err());
    }

    #[test]
    fn hs2_reaa6x_hourly_intervals_span_days_on_the_wall_clock_grid() {
        let mut hourly = recurrence(RecurrenceKind::Hourly, "2026-11-25");
        hourly.every = Some(37);
        let slots = slots_through(
            &hourly,
            "09:00",
            at("2026-11-25T00:00"),
            at("2026-12-31T00:00"),
            4,
        )
        .unwrap();
        assert_eq!(
            render(&slots),
            [
                "2026-11-25T09:00",
                "2026-11-26T22:00",
                "2026-11-28T11:00",
                "2026-11-30T00:00"
            ]
        );
        // A window long after the anchor lands on the grid, not on the window start.
        hourly.every = Some(1000);
        let slots = slots_through(
            &hourly,
            "09:00",
            at("2027-06-01T00:00"),
            at("2030-01-01T00:00"),
            2,
        )
        .unwrap();
        assert_eq!(render(&slots), ["2027-06-21T17:00", "2027-08-02T09:00"]);
        // An include date adds only the grid slots that fall on it, which may be none;
        // an exclude date drops the one slot on it; count counts grid occurrences.
        hourly.every = Some(37);
        hourly.include_dates = vec!["2026-11-24".into()];
        hourly.exclude_dates = vec!["2026-11-26".into()];
        hourly.count = Some(3);
        let slots = slots_through(
            &hourly,
            "09:00",
            at("2026-11-20T00:00"),
            at("2026-12-31T00:00"),
            10,
        )
        .unwrap();
        assert_eq!(
            render(&slots),
            ["2026-11-25T09:00", "2026-11-28T11:00", "2026-11-30T00:00"]
        );
    }

    #[test]
    fn hs2_reaa6x_long_hourly_intervals_resolve_across_daylight_saving_changes() {
        let mut hourly = recurrence(RecurrenceKind::Hourly, "2026-03-07");
        hourly.every = Some(37);
        let zoned = zoned::Zoned {
            time_zone: "America/New_York",
            local_time: "12:00",
            recurrence: &hourly,
        };
        let now = "2026-03-07T00:00:00Z".parse::<jiff::Timestamp>().unwrap();
        let runs = |zoned: &zoned::Zoned<'_>, count| {
            zoned
                .next(now, count)
                .unwrap()
                .into_iter()
                .map(|occurrence| format!("{} {}", occurrence.key, occurrence.instant))
                .collect::<Vec<_>>()
        };
        // The grid counts wall-clock hours, so the step across spring forward lasts 36
        // elapsed hours and the following runs keep their local times in EDT.
        let spring = runs(&zoned, 3);
        assert_eq!(spring.len(), 3, "{spring:?}");
        assert!(spring[0].ends_with("2026-03-07T17:00:00Z"), "{spring:?}");
        assert!(spring[1].ends_with("2026-03-09T05:00:00Z"), "{spring:?}");
        assert!(spring[2].ends_with("2026-03-10T18:00:00Z"), "{spring:?}");
        // The largest interval still yields three runs inside the host's search.
        hourly.every = Some(MAX_INTERVAL_HOURS);
        let zoned = zoned::Zoned {
            time_zone: "America/New_York",
            local_time: "12:00",
            recurrence: &hourly,
        };
        let yearly = runs(&zoned, 3);
        assert_eq!(yearly.len(), 3, "{yearly:?}");
        assert!(yearly[2].ends_with("2028-03-06T17:00:00Z"), "{yearly:?}");
    }

    #[test]
    fn hs2_29v4zg_minimum_interval_and_kind_validation() {
        let mut minutely = recurrence(RecurrenceKind::Minutely, "2026-11-25");
        minutely.every = Some(MIN_INTERVAL_MINUTES - 1);
        assert!(
            minutely
                .validate()
                .unwrap_err()
                .contains("between 5 and 1440")
        );
        minutely.every = Some(MIN_INTERVAL_MINUTES);
        minutely.validate().unwrap();
        minutely.every = Some(MAX_INTERVAL_MINUTES + 1);
        assert!(minutely.validate().is_err());
        let mut hourly = recurrence(RecurrenceKind::Hourly, "2026-11-25");
        hourly.every = Some(MAX_INTERVAL_HOURS + 1);
        assert!(
            hourly
                .validate()
                .unwrap_err()
                .contains("between 1 and 8760")
        );
        for every in [25, 37, 99, 1000, MAX_INTERVAL_HOURS] {
            hourly.every = Some(every);
            hourly.validate().unwrap();
        }
        hourly.every = Some(0);
        assert!(hourly.validate().is_err());
        hourly.every = None;
        assert!(hourly.validate().is_err());
        hourly.every = Some(1);
        hourly.start_date = None;
        assert!(hourly.validate().is_err());
        // Date kinds keep their own bounds and refuse slot enumeration.
        let daily = recurrence(RecurrenceKind::Daily, "2026-11-25");
        assert!(
            slots_through(
                &daily,
                "09:00",
                at("2026-11-25T00:00"),
                at("2026-11-26T00:00"),
                1
            )
            .is_err()
        );
        let mut hourly = recurrence(RecurrenceKind::Hourly, "2026-11-25");
        hourly.every = Some(1);
        assert!(
            dates_through(
                &hourly,
                parse_date("2026-11-24").unwrap(),
                parse_date("2026-11-26").unwrap(),
                1
            )
            .is_err()
        );
        assert_eq!(hourly.interval_minutes(), Some(60));
        assert_eq!(daily.interval_minutes(), None);
    }

    #[test]
    fn hs2_29v4zg_old_records_load_and_reserialize_unchanged() {
        let stored = serde_json::json!([{
            "schedule": {
                "command_id": "daily-summary",
                "time_zone": "America/New_York",
                "local_time": "09:00",
                "action": "create_ticket",
                "recurrence": {"kind": "daily", "start_date": "2026-03-07", "every": 1}
            },
            "last_processed_date": "2026-03-08",
            "history": [{"occurrence_date": "2026-03-08", "outcome": "created", "ticket_slug": "SY-1"}]
        }]);
        let records: Vec<ScheduleRecord> = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(records[0].last_processed_time, None);
        assert_eq!(records[0].history[0].occurrence_time, None);
        assert_eq!(records[0].history[0].key(), "2026-03-08");
        assert_eq!(records[0].sub_day_cursor(), None);
        let mut round_trip = serde_json::to_value(&records).unwrap();
        // `paused: false` is the only field the current writer always emits.
        round_trip[0]["schedule"]
            .as_object_mut()
            .unwrap()
            .remove("paused");
        assert_eq!(round_trip, stored);
        assert_eq!(
            occurrence_tag("c", "2026-03-08"),
            "hs2-occurrence:c:2026-03-08"
        );

        let sub_day = serde_json::json!({
            "schedule": {
                "command_id": "cleanup", "time_zone": "UTC", "local_time": "09:00",
                "action": "create_ticket", "paused": false,
                "recurrence": {"kind": "hourly", "start_date": "2026-11-25", "every": 1}
            },
            "last_processed_date": "2026-11-25", "last_processed_time": "10:00",
            "history": [{"occurrence_date": "2026-11-25", "occurrence_time": "10:00", "outcome": "created"}]
        });
        let record: ScheduleRecord = serde_json::from_value(sub_day.clone()).unwrap();
        record.schedule.validate().unwrap();
        assert_eq!(record.sub_day_cursor(), Some(at("2026-11-25T10:00")));
        assert_eq!(record.history[0].key(), "2026-11-25T10:00");
        assert_eq!(serde_json::to_value(&record).unwrap(), sub_day);
        assert_eq!(
            occurrence_tag_at("cleanup", "2026-11-25", "10:00"),
            "hs2-occurrence:cleanup:2026-11-25t1000"
        );
    }

    /// HS2-SAFSHN: sharing a command shares the command only. Its schedule never leaves this
    /// machine's Local scope: writers refuse the committed and machine-wide scopes, and a
    /// schedule someone committed by hand is never read, so a teammate's pull cannot make
    /// this machine run it.
    #[test]
    fn hs2_safshn_schedules_are_never_shared_with_the_project() {
        let project = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let settings = crate::Settings::for_project_with_global_home(project.path(), home.path());
        let record = serde_json::json!([{
            "schedule": {
                "command_id": "review", "time_zone": "UTC", "local_time": "09:00",
                "recurrence": {"kind": "daily", "start_date": "2031-01-01", "every": 1}
            }
        }]);
        for scope in [crate::Scope::Shared, crate::Scope::Global] {
            let error = settings
                .set(SETTING, record.clone(), scope)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("command schedules must be project-local"),
                "{error}"
            );
        }
        assert!(!project.path().join(".hotsheet2/settings.json").exists());
        assert!(from_settings(&settings).unwrap().is_empty());

        // A shared command plus a schedule committed straight into the shared file, as a
        // teammate's pull would deliver it: the command resolves, the schedule does not.
        std::fs::create_dir_all(project.path().join(".hotsheet2")).unwrap();
        std::fs::write(
            project.path().join(".hotsheet2/settings.json"),
            serde_json::json!({
                "$hotsheetSchema": 1,
                "commands": [{"id": "review", "kind": "ai", "title": "Review", "prompt": "Review."}],
                (SETTING): record.clone(),
            })
            .to_string(),
        )
        .unwrap();
        let commands = crate::commands::from_settings(&settings).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].id, "review");
        assert!(from_settings(&settings).unwrap().is_empty());

        // Opting in on this machine writes Local only and leaves the shared file alone.
        let shared_path = project.path().join(".hotsheet2/settings.json");
        let shared = std::fs::read(&shared_path).unwrap();
        settings.set(SETTING, record, crate::Scope::Local).unwrap();
        assert_eq!(from_settings(&settings).unwrap().len(), 1);
        assert_eq!(std::fs::read(&shared_path).unwrap(), shared);
    }
}
