//! HS2-ZYWCKS: the headless command-schedule surface. Each request goes through the local
//! server's `/checkouts/{id}/command-schedules` routes when one runs, so the scheduler wakes
//! and the web client updates. Without a server, `set` and `delete` write the checkout's
//! local settings with the same validation and cursor rules the server uses
//! (`command_schedules::saving`), and `list` and `preview` compute from the same engine.
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand, ValueEnum};
use hotsheet_ticketing::Scope;
use hotsheet_ticketing::command_schedules::{
    self, CommandSchedule, DayRule, Recurrence, RecurrenceKind, ScheduleAction, ScheduleRecord,
    saving,
};
use hotsheet_ticketing::commands;
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::urlencoding_component;

#[derive(Subcommand)]
pub(crate) enum ScheduleCmd {
    /// The checkout's command schedules, with their next three runs and recent outcomes.
    List { checkout: String },
    /// Create or replace an AI command's schedule and print it with its next three runs.
    /// Repeating the same command changes nothing; a changed rule starts from now, so
    /// nothing already past runs.
    Set {
        checkout: String,
        command_id: String,
        #[command(flatten)]
        spec: ScheduleSpec,
    },
    /// The next three runs of a schedule, without saving it.
    Preview {
        checkout: String,
        #[command(flatten)]
        spec: ScheduleSpec,
    },
    /// Remove a command's schedule. Removing one that does not exist changes nothing.
    Delete {
        checkout: String,
        command_id: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Repeats {
    Once,
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    SelectedDates,
}

#[derive(Clone, Copy, ValueEnum)]
enum On {
    /// `--days`, for example `1,3-5`.
    DayOfMonth,
    LastDay,
    /// `--occurrence` and `--weekday`, for example the first Tuesday.
    WeekdayOccurrence,
}

#[derive(Clone, Copy, ValueEnum)]
enum Action {
    /// Follow the command's own action; a shell or program command runs (HS2-8J7ZRF).
    CommandDefault,
    CreateTicket,
    NewAiSession,
    ReuseOrNewAiSession,
    /// Run a shell or program command as a background Job (HS2-8J7ZRF).
    RunCommand,
}

/// One schedule, as the Schedule Command dialog sets it.
#[derive(Args)]
pub(crate) struct ScheduleSpec {
    /// How the schedule repeats.
    #[arg(long, value_enum)]
    repeats: Repeats,
    /// Local time `HH:MM`: when a date kind runs, or a sub-day kind's first run.
    #[arg(long)]
    at: String,
    /// IANA time zone. Defaults to this machine's zone.
    #[arg(long)]
    time_zone: Option<String>,
    /// The date of a one-time schedule (`YYYY-MM-DD`).
    #[arg(long)]
    date: Option<String>,
    /// The first date of a repeating schedule (`YYYY-MM-DD`). Defaults to today in the
    /// time zone; pass it to make a repeated `set` exactly idempotent.
    #[arg(long)]
    start: Option<String>,
    /// Every N minutes, hours, days, weeks, months or years. Defaults to 1 (5 minutes for
    /// `minutely`, the floor).
    #[arg(long)]
    every: Option<u16>,
    /// Weekly days: `mon,wed,fri` (or 1 to 7, Monday first).
    #[arg(long, value_delimiter = ',')]
    weekdays: Vec<String>,
    /// Which day of the month a monthly or yearly schedule runs on. Defaults to
    /// `day-of-month` with `--days`, else the start date's day.
    #[arg(long, value_enum)]
    on: Option<On>,
    /// Days of the month with `--on day-of-month`: `1,3-5`.
    #[arg(long)]
    days: Option<String>,
    /// With `--on weekday-occurrence`: 1 to 5, or `last`.
    #[arg(long)]
    occurrence: Option<String>,
    /// With `--on weekday-occurrence`: `mon` to `sun` (or 1 to 7).
    #[arg(long)]
    weekday: Option<String>,
    /// A yearly schedule's month, 1 to 12. Defaults to the start date's month.
    #[arg(long)]
    month: Option<u8>,
    /// Selected dates: dates and inclusive ranges, `2027-01-05, 2027-02-01/2027-02-14`
    /// (a range may also read `2027-02-01 - 2027-02-14`).
    #[arg(long)]
    dates: Option<String>,
    /// The last date a repeating schedule may run (`YYYY-MM-DD`). Omit for never.
    #[arg(long)]
    end: Option<String>,
    /// Stop after this many runs.
    #[arg(long)]
    count: Option<u16>,
    /// Dates and inclusive ranges to skip, as for `--dates`.
    #[arg(long)]
    exclude: Option<String>,
    /// What each run does.
    #[arg(long, value_enum, default_value = "command-default")]
    action: Action,
    /// Save the schedule paused.
    #[arg(long)]
    paused: bool,
}

const WEEKDAY_NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

fn weekday_number(raw: &str) -> Result<u8> {
    let text = raw.trim().to_ascii_lowercase();
    if let Ok(number) = text.parse::<u8>()
        && (1..=7).contains(&number)
    {
        return Ok(number);
    }
    WEEKDAY_NAMES
        .iter()
        .position(|name| text.starts_with(name))
        .map(|index| index as u8 + 1)
        .ok_or_else(|| anyhow!("'{raw}' is not a weekday (mon to sun, or 1 to 7)"))
}

/// Date-list items as the host stores them: a date, or an ISO 8601 `start/end` range. A
/// range may be typed with ` - `, `..` or a dash between the dates, as in the dialog.
fn date_items(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            let compact: String = item.split_whitespace().collect();
            match compact.len() {
                21 if compact.as_bytes()[10] == b'-' || compact.as_bytes()[10] == b'/' => {
                    format!("{}/{}", &compact[..10], &compact[11..])
                }
                22 if &compact[10..12] == ".." => format!("{}/{}", &compact[..10], &compact[12..]),
                _ => compact,
            }
        })
        .collect()
}

fn system_time_zone() -> Result<String> {
    jiff::tz::TimeZone::system()
        .iana_name()
        .map(str::to_owned)
        .context("this machine's time zone has no IANA name; pass --time-zone")
}

impl ScheduleSpec {
    /// The schedule this spec describes, before the host validates it.
    fn schedule(&self, command_id: &str, now: Timestamp) -> Result<CommandSchedule> {
        let time_zone = match &self.time_zone {
            Some(zone) => zone.clone(),
            None => system_time_zone()?,
        };
        // HS2-NS1B5Q: the default name comes from this machine; any name resolves from the bundle.
        let zone = hotsheet_ticketing::zone_database::named(&time_zone)
            .with_context(|| format!("unknown time zone '{time_zone}'"))?;
        let today = command_schedules::zoned::local_date(&zone, now).map_err(|e| anyhow!(e))?;
        let kind = match self.repeats {
            Repeats::Once => RecurrenceKind::Once,
            Repeats::Minutely => RecurrenceKind::Minutely,
            Repeats::Hourly => RecurrenceKind::Hourly,
            Repeats::Daily => RecurrenceKind::Daily,
            Repeats::Weekly => RecurrenceKind::Weekly,
            Repeats::Monthly => RecurrenceKind::Monthly,
            Repeats::Yearly => RecurrenceKind::Yearly,
            Repeats::SelectedDates => RecurrenceKind::SelectedDates,
        };
        let repeating = !matches!(kind, RecurrenceKind::Once | RecurrenceKind::SelectedDates);
        let start = self.start.clone().unwrap_or_else(|| today.to_string());
        let start_date = command_schedules::parse_date(&start).map_err(|e| anyhow!(e))?;
        let on = matches!(kind, RecurrenceKind::Monthly | RecurrenceKind::Yearly)
            .then(|| self.day_rule(start_date.day()))
            .transpose()?;
        let recurrence = Recurrence {
            kind,
            date: (kind == RecurrenceKind::Once)
                .then(|| self.date.clone().unwrap_or_else(|| today.to_string())),
            start_date: repeating.then_some(start),
            every: repeating.then(|| {
                self.every.unwrap_or(if kind == RecurrenceKind::Minutely {
                    command_schedules::MIN_INTERVAL_MINUTES
                } else {
                    1
                })
            }),
            weekdays: if kind == RecurrenceKind::Weekly {
                if self.weekdays.is_empty() {
                    vec![start_date.weekday().number_from_monday()]
                } else {
                    self.weekdays
                        .iter()
                        .map(|day| weekday_number(day))
                        .collect::<Result<_>>()?
                }
            } else {
                Vec::new()
            },
            on,
            month: (kind == RecurrenceKind::Yearly)
                .then(|| self.month.unwrap_or(start_date.month() as u8)),
            dates: if kind == RecurrenceKind::SelectedDates {
                date_items(self.dates.as_deref().unwrap_or_default())
            } else {
                Vec::new()
            },
            end_date: if repeating { self.end.clone() } else { None },
            count: if repeating { self.count } else { None },
            include_dates: Vec::new(),
            exclude_dates: if repeating {
                date_items(self.exclude.as_deref().unwrap_or_default())
            } else {
                Vec::new()
            },
        };
        Ok(CommandSchedule {
            command_id: command_id.to_owned(),
            time_zone,
            local_time: self.at.clone(),
            action: match self.action {
                Action::CommandDefault => None,
                Action::CreateTicket => Some(ScheduleAction::CreateTicket),
                Action::NewAiSession => Some(ScheduleAction::NewAiSession),
                Action::ReuseOrNewAiSession => Some(ScheduleAction::ReuseOrNewAiSession),
                Action::RunCommand => Some(ScheduleAction::RunCommand),
            },
            paused: self.paused,
            recurrence,
        })
    }

    fn day_rule(&self, start_day: u8) -> Result<DayRule> {
        let on = self.on.unwrap_or(On::DayOfMonth);
        Ok(match on {
            On::LastDay => DayRule::LastDay,
            On::WeekdayOccurrence => {
                let ordinal = match self.occurrence.as_deref().map(str::trim) {
                    Some("last") => -1,
                    Some(text) => text
                        .parse::<i8>()
                        .ok()
                        .filter(|value| (1..=5).contains(value))
                        .ok_or_else(|| anyhow!("--occurrence takes 1 to 5, or last"))?,
                    None => bail!("--on weekday-occurrence needs --occurrence and --weekday"),
                };
                let weekday = weekday_number(
                    self.weekday
                        .as_deref()
                        .ok_or_else(|| anyhow!("--on weekday-occurrence needs --weekday"))?,
                )?;
                DayRule::WeekdayOrdinal { ordinal, weekday }
            }
            On::DayOfMonth => {
                let days = match &self.days {
                    Some(raw) => command_schedules::parse_day_list(raw).map_err(|e| anyhow!(e))?,
                    None => vec![start_day],
                };
                // One day keeps the form older hosts read (HS2-GRZ1MD).
                if let [day] = days[..] {
                    DayRule::DayOfMonth {
                        day: Some(day),
                        days: Vec::new(),
                    }
                } else {
                    DayRule::DayOfMonth { day: None, days }
                }
            }
        })
    }
}

/// The body the server's schedule routes take.
fn input_body(schedule: &CommandSchedule) -> Result<Value> {
    Ok(json!({
        "time_zone": schedule.time_zone,
        "local_time": schedule.local_time,
        "action": schedule.action,
        "paused": schedule.paused,
        "recurrence": serde_json::to_value(&schedule.recurrence)?,
    }))
}

fn base_route(checkout: &str) -> String {
    format!(
        "checkouts/{}/command-schedules",
        urlencoding_component(checkout)
    )
}

pub(crate) fn run(store: &Path, cmd: ScheduleCmd) -> Result<()> {
    let now = Timestamp::now();
    let server = super::server::local_project_host(store).ok();
    let result = match (cmd, server) {
        (ScheduleCmd::List { checkout }, Some(server)) => {
            super::server::server_json_with_body(&server, "GET", &base_route(&checkout), None)?
        }
        (
            ScheduleCmd::Set {
                checkout,
                command_id,
                spec,
            },
            Some(server),
        ) => {
            let body = input_body(&spec.schedule(&command_id, now)?)?;
            let route = format!(
                "{}/{}",
                base_route(&checkout),
                urlencoding_component(&command_id)
            );
            super::server::server_json_with_body(&server, "PUT", &route, Some(&body))?
        }
        (ScheduleCmd::Preview { checkout, spec }, Some(server)) => {
            let body = input_body(&spec.schedule("preview", now)?)?;
            let route = format!("{}/preview", base_route(&checkout));
            super::server::server_json_with_body(&server, "POST", &route, Some(&body))?
        }
        (
            ScheduleCmd::Delete {
                checkout,
                command_id,
            },
            Some(server),
        ) => {
            let route = format!(
                "{}/{}",
                base_route(&checkout),
                urlencoding_component(&command_id)
            );
            super::server::server_json_with_body(&server, "DELETE", &route, None)?;
            json!({"deleted": command_id})
        }
        (cmd, None) => offline(cmd, now)?,
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

/// Without a local server: the same validation and cursor rules, written to the checkout's
/// local settings. A server started later reads them on its first pass.
fn offline(cmd: ScheduleCmd, now: Timestamp) -> Result<Value> {
    let checkout_settings = |reference: &str| -> Result<hotsheet_ticketing::Settings> {
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            hotsheet_plugins::hotsheet_home().join("checkouts.json"),
        );
        Ok(registry
            .resolve(reference)
            .with_context(|| format!("unknown checkout '{reference}'"))?
            .settings())
    };
    let records = |settings: &hotsheet_ticketing::Settings| {
        command_schedules::from_settings(settings).context("reading command schedules")
    };
    let view = |record: &ScheduleRecord| -> Result<Value> {
        Ok(json!({
            "schedule": record.schedule,
            "next_runs": runs(&record.schedule, now)?,
            "history": record.history,
        }))
    };
    let value = match cmd {
        ScheduleCmd::List { checkout } => {
            let settings = checkout_settings(&checkout)?;
            Value::Array(
                records(&settings)?
                    .iter()
                    .map(view)
                    .collect::<Result<_>>()?,
            )
        }
        ScheduleCmd::Preview { checkout, spec } => {
            checkout_settings(&checkout)?;
            let schedule = spec.schedule("preview", now)?;
            schedule.validate().map_err(|e| anyhow!(e))?;
            json!({"next_runs": runs(&schedule, now)?})
        }
        ScheduleCmd::Set {
            checkout,
            command_id,
            spec,
        } => {
            let settings = checkout_settings(&checkout)?;
            let definitions = commands::from_settings(&settings).context("reading commands")?;
            let Some(command) = definitions.iter().find(|command| command.id == command_id) else {
                bail!("schedules require an existing command");
            };
            let schedule = spec.schedule(&command_id, now)?;
            // The server's rule (HS2-8J7ZRF): shell and program schedules run or queue a ticket.
            command_schedules::check_action(command.kind, schedule.action)
                .map_err(|e| anyhow!(e))?;
            let prior = records(&settings)?;
            let (next, record) = saving::upsert(&prior, schedule, now).map_err(|e| anyhow!(e))?;
            write(&settings, &prior, &next)?;
            view(&record)?
        }
        ScheduleCmd::Delete {
            checkout,
            command_id,
        } => {
            let settings = checkout_settings(&checkout)?;
            let prior = records(&settings)?;
            let next: Vec<_> = prior
                .iter()
                .filter(|record| record.schedule.command_id != command_id)
                .cloned()
                .collect();
            if next.len() != prior.len() {
                write(&settings, &prior, &next)?;
            }
            json!({"deleted": command_id})
        }
    };
    eprintln!(
        "No local Hot Sheet server is running; used the checkout's settings directly. A server started later picks the schedules up."
    );
    Ok(value)
}

fn runs(schedule: &CommandSchedule, now: Timestamp) -> Result<Vec<String>> {
    Ok(saving::next_runs(schedule, now, 3)
        .map_err(|e| anyhow!(e))?
        .into_iter()
        .map(|instant| instant.to_string())
        .collect())
}

/// Write only if nothing else changed the schedules since they were read.
fn write(
    settings: &hotsheet_ticketing::Settings,
    prior: &[ScheduleRecord],
    next: &[ScheduleRecord],
) -> Result<()> {
    let prior = serde_json::to_value(prior)?;
    let written = settings.set_if(
        command_schedules::SETTING,
        serde_json::to_value(next)?,
        Scope::Local,
        |current| current.cloned().unwrap_or_else(|| json!([])) == prior,
    )?;
    if !written {
        bail!("command schedules changed while saving; run the command again");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        cmd: ScheduleCmd,
    }

    fn spec(args: &[&str]) -> ScheduleSpec {
        let mut argv = vec!["test", "preview", "demo"];
        argv.extend_from_slice(args);
        match Cli::parse_from(argv).cmd {
            ScheduleCmd::Preview { spec, .. } => spec,
            _ => unreachable!(),
        }
    }

    fn now() -> Timestamp {
        "2026-12-05T12:00:00Z".parse().unwrap()
    }

    #[test]
    fn hs2_zywcks_flags_build_every_recurrence_kind() {
        let weekly = spec(&[
            "--repeats",
            "weekly",
            "--at",
            "09:00",
            "--time-zone",
            "UTC",
            "--start",
            "2027-01-04",
            "--weekdays",
            "mon,wed,5",
            "--every",
            "2",
            "--exclude",
            "2027-02-01 - 2027-02-03",
        ])
        .schedule("review", now())
        .unwrap();
        assert_eq!(weekly.recurrence.weekdays, [1, 3, 5]);
        assert_eq!(weekly.recurrence.every, Some(2));
        assert_eq!(weekly.recurrence.exclude_dates, ["2027-02-01/2027-02-03"]);
        assert_eq!(weekly.action, None);
        weekly.validate().unwrap();

        let monthly = spec(&[
            "--repeats",
            "monthly",
            "--at",
            "08:00",
            "--time-zone",
            "UTC",
            "--start",
            "2027-01-01",
            "--days",
            "1,3-5",
        ])
        .schedule("review", now())
        .unwrap();
        assert_eq!(
            monthly.recurrence.on,
            Some(DayRule::DayOfMonth {
                day: None,
                days: vec![1, 3, 4, 5]
            })
        );
        let single = spec(&[
            "--repeats",
            "yearly",
            "--at",
            "08:00",
            "--time-zone",
            "UTC",
            "--start",
            "2027-03-15",
        ])
        .schedule("review", now())
        .unwrap();
        assert_eq!(single.recurrence.month, Some(3));
        assert_eq!(
            single.recurrence.on,
            Some(DayRule::DayOfMonth {
                day: Some(15),
                days: Vec::new()
            })
        );
        let ordinal = spec(&[
            "--repeats",
            "monthly",
            "--at",
            "08:00",
            "--time-zone",
            "UTC",
            "--on",
            "weekday-occurrence",
            "--occurrence",
            "last",
            "--weekday",
            "fri",
            "--action",
            "new-ai-session",
            "--paused",
        ])
        .schedule("review", now())
        .unwrap();
        assert_eq!(
            ordinal.recurrence.on,
            Some(DayRule::WeekdayOrdinal {
                ordinal: -1,
                weekday: 5
            })
        );
        assert_eq!(ordinal.action, Some(ScheduleAction::NewAiSession));
        assert!(ordinal.paused);
        // Defaults: today in the zone, every 1 (5 for minutes), the start's weekday.
        let minutes = spec(&[
            "--repeats",
            "minutely",
            "--at",
            "00:00",
            "--time-zone",
            "UTC",
        ])
        .schedule("review", now())
        .unwrap();
        assert_eq!(minutes.recurrence.start_date.as_deref(), Some("2026-12-05"));
        assert_eq!(minutes.recurrence.every, Some(5));
        let once = spec(&["--repeats", "once", "--at", "18:00", "--time-zone", "UTC"])
            .schedule("review", now())
            .unwrap();
        assert_eq!(once.recurrence.date.as_deref(), Some("2026-12-05"));
        assert_eq!(once.recurrence.start_date, None);
        let selected = spec(&[
            "--repeats",
            "selected-dates",
            "--at",
            "07:00",
            "--time-zone",
            "UTC",
            "--dates",
            "2027-03-10, 2027-03-01..2027-03-03,2027-04-01/2027-04-02",
        ])
        .schedule("review", now())
        .unwrap();
        assert_eq!(
            selected.recurrence.dates,
            [
                "2027-03-10",
                "2027-03-01/2027-03-03",
                "2027-04-01/2027-04-02"
            ]
        );
        assert_eq!(selected.recurrence.every, None);
    }

    #[test]
    fn hs2_zywcks_bad_flags_name_the_problem() {
        let error = |args: &[&str]| {
            spec(args)
                .schedule("review", now())
                .unwrap_err()
                .to_string()
        };
        assert!(
            error(&[
                "--repeats",
                "weekly",
                "--at",
                "09:00",
                "--time-zone",
                "UTC",
                "--weekdays",
                "funday"
            ])
            .contains("'funday' is not a weekday")
        );
        assert!(
            error(&[
                "--repeats",
                "monthly",
                "--at",
                "09:00",
                "--time-zone",
                "UTC",
                "--days",
                "1,40"
            ])
            .contains("'40'")
        );
        assert!(
            error(&[
                "--repeats",
                "daily",
                "--at",
                "09:00",
                "--time-zone",
                "Mars/Olympus"
            ])
            .contains("unknown time zone 'Mars/Olympus'")
        );
        assert!(
            error(&[
                "--repeats",
                "monthly",
                "--at",
                "09:00",
                "--time-zone",
                "UTC",
                "--on",
                "weekday-occurrence"
            ])
            .contains("--occurrence")
        );
    }
}
