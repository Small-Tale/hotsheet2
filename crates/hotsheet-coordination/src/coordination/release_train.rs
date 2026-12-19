//! Release train (HS2-RCKZSE): ci-staged integration whose `main` moves only when a train
//! departs, at a scheduled time or on an explicit command, never after every green run.
//!
//! A departure is open while it is newer than the last promotion. A scheduled departure is
//! derived from the schedule and the ledger alone, so a restart recomputes it and missed
//! occurrences coalesce into one. A commanded departure is recorded in the batch ledger. An
//! open departure stays open until a green staged tip is promoted: a red or pending tip at
//! train time leaves `main` where it is, and the train leaves with the newest green tip once
//! there is one. Batches stacked above that tip wait for the next train.

use hotsheet_ticketing::orchestration::{TriggerSchedule, schedule_due_at, schedule_next_ms};
use serde::{Deserialize, Serialize};

use super::batch::{BatchLedger, BatchState, MAX_REASON_CHARS};
use super::strategy::{PolicyResult, StrategyPolicyError};

/// The policy part of a release train: an optional schedule. Without one, only an explicit
/// `coordination train-depart` sends the train.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseTrain {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<TriggerSchedule>,
}

impl ReleaseTrain {
    pub fn validate(&self) -> PolicyResult<()> {
        let Some(schedule) = &self.schedule else {
            return Ok(());
        };
        if hotsheet_ticketing::command_schedules::zoned::zone(&schedule.time_zone).is_err() {
            return Err(StrategyPolicyError::Invalid(format!(
                "release train time zone {:?} is unknown",
                schedule.time_zone
            )));
        }
        if hotsheet_ticketing::command_schedules::parse_local_time(&schedule.local_time).is_err() {
            return Err(StrategyPolicyError::Invalid(
                "release train local time must be HH:mm".into(),
            ));
        }
        schedule.recurrence.validate().map_err(|error| {
            StrategyPolicyError::Invalid(format!("release train recurrence: {error}"))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepartureSource {
    Schedule,
    Command,
}

/// A commanded departure, as the batch ledger records it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrainDeparture {
    pub id: String,
    /// Unix seconds.
    pub requested_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The departure a promotion may use now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenDeparture {
    /// The shared train id every promoted batch records.
    pub id: String,
    pub source: DepartureSource,
    /// Unix seconds: the scheduled instant or the command time.
    pub at: i64,
    /// Earlier scheduled occurrences this one covers (missed while nothing promoted).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub coalesced: u32,
}

const fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// What `coordination train-status`, `batch-status` and the Workers view report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrainStatus {
    pub scheduled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_departure: Option<OpenDeparture>,
    /// Unix seconds of the next scheduled departure after now, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_departure_at: Option<i64>,
    /// The newest green staged batch a departure would promote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_batch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_commit: Option<String>,
    /// Slugs of every staged, unpromoted member: the pending train contents.
    pub pending_tickets: Vec<String>,
    /// Why an open departure cannot leave yet: `no_staged_work`, `tip_in_ci` or `red_tip`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    /// The train id of the last promotion, if it departed on a train.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_train: Option<String>,
}

/// Unix seconds of the last promotion to main, if any.
pub fn last_promotion(ledger: &BatchLedger) -> Option<i64> {
    ledger
        .batches
        .values()
        .filter_map(|batch| batch.staging.as_ref().and_then(|s| s.promoted_at))
        .max()
}

/// The departure open at `now`, if any. The newer of the scheduled and commanded one wins.
pub fn open_departure(
    ledger: &BatchLedger,
    train: &ReleaseTrain,
    now: i64,
) -> Option<OpenDeparture> {
    let last = last_promotion(ledger);
    let commanded = ledger
        .train_departures
        .iter()
        .filter(|departure| last.is_none_or(|last| departure.requested_at > last))
        .filter(|departure| departure.requested_at <= now)
        .max_by_key(|departure| departure.requested_at)
        .map(|departure| OpenDeparture {
            id: departure.id.clone(),
            source: DepartureSource::Command,
            at: departure.requested_at,
            coalesced: 0,
        });
    // Before the first promotion, a schedule counts from when work was first staged.
    let since = last.or_else(|| {
        ledger
            .batches
            .values()
            .filter(|batch| batch.staging.is_some())
            .map(|batch| batch.opened_at)
            .min()
            .map(|opened| opened.saturating_sub(1))
    });
    let scheduled = train
        .schedule
        .as_ref()
        .zip(since)
        .and_then(|(schedule, since)| {
            let after = u64::try_from(since).ok()?.checked_mul(1000)?;
            let now_ms = u64::try_from(now).ok()?.checked_mul(1000)?;
            let due = schedule_due_at(schedule, after, now_ms)?;
            Some(OpenDeparture {
                id: format!("schedule-{}", due.key),
                source: DepartureSource::Schedule,
                at: i64::try_from(due.instant_ms / 1000).ok()?,
                coalesced: due.coalesced,
            })
        });
    match (commanded, scheduled) {
        (Some(command), Some(schedule)) => Some(if command.at >= schedule.at {
            command
        } else {
            schedule
        }),
        (command, schedule) => command.or(schedule),
    }
}

/// The next scheduled departure strictly after `now`, in Unix seconds.
pub fn next_departure(train: &ReleaseTrain, now: i64) -> Option<i64> {
    let schedule = train.schedule.as_ref()?;
    let now_ms = u64::try_from(now).ok()?.checked_mul(1000)?;
    schedule_next_ms(schedule, now_ms, 1)
        .first()
        .and_then(|at| i64::try_from(at / 1000).ok())
}

pub fn train_status(ledger: &BatchLedger, train: &ReleaseTrain, now: i64) -> TrainStatus {
    let staged_pending = || {
        ledger.batches.values().filter(|batch| {
            batch.staging.is_some()
                && matches!(
                    batch.state,
                    BatchState::Ci | BatchState::Green | BatchState::Red
                )
        })
    };
    let ready = staged_pending()
        .filter(|batch| batch.state == BatchState::Green)
        .filter(|batch| {
            batch
                .staging
                .as_ref()
                .and_then(|s| s.staged_commit.as_ref())
                .is_some()
        })
        .max_by_key(|batch| batch.pushed_at.unwrap_or(batch.opened_at));
    let open = open_departure(ledger, train, now);
    let blocked = match (&open, ready) {
        (Some(_), None) => Some(if staged_pending().any(|b| b.state == BatchState::Red) {
            "red_tip"
        } else if staged_pending().any(|b| b.state == BatchState::Ci) {
            "tip_in_ci"
        } else {
            "no_staged_work"
        }),
        _ => None,
    };
    let last_train = ledger
        .batches
        .values()
        .filter_map(|batch| {
            let staging = batch.staging.as_ref()?;
            Some((staging.promoted_at?, staging.train.clone()?))
        })
        .max_by_key(|(at, _)| *at)
        .map(|(_, train)| train);
    let mut pending_tickets: Vec<String> = staged_pending()
        .flat_map(|batch| batch.tickets.iter().map(|ticket| ticket.slug.clone()))
        .collect();
    pending_tickets.sort();
    pending_tickets.dedup();
    TrainStatus {
        scheduled: train.schedule.is_some(),
        open_departure: open,
        next_departure_at: next_departure(train, now),
        ready_batch: ready.map(|batch| batch.id.clone()),
        ready_commit: ready
            .and_then(|batch| batch.staging.as_ref().and_then(|s| s.staged_commit.clone())),
        pending_tickets,
        blocked: blocked.map(str::to_owned),
        last_train,
    }
}

/// Validate a commanded departure's free text.
pub fn check_departure_text(
    requested_by: Option<&str>,
    reason: Option<&str>,
) -> Result<(), String> {
    for (label, value) in [("requested-by", requested_by), ("reason", reason)] {
        if let Some(value) = value
            && (value.trim().is_empty()
                || value.chars().count() > MAX_REASON_CHARS
                || value.chars().any(char::is_control))
        {
            return Err(format!(
                "train departure {label} must be one non-empty line of at most {MAX_REASON_CHARS} characters"
            ));
        }
    }
    Ok(())
}

impl super::Coordinator {
    /// The release train of the project's effective development strategy, if it has one.
    /// Like the green-main cadence, it follows the committed project default.
    pub fn release_train(&self) -> Result<Option<ReleaseTrain>, super::CoordinationError> {
        let settings = super::strategy::StrategyPolicy::settings_for_checkout(
            &self.project,
            &self.registry_home,
        )?;
        let (policy, integration) =
            super::development_strategy::DevelopmentPolicy::read_pair(&settings)?;
        Ok(policy
            .resolve(&integration, None, None)?
            .custom
            .and_then(|custom| custom.release_train))
    }

    /// The train's status at `now`, or `None` when the effective strategy has no train.
    pub fn train_status(&self, now: i64) -> Result<Option<TrainStatus>, super::CoordinationError> {
        let Some(train) = self.release_train()? else {
            return Ok(None);
        };
        let ledger = self.batch_ledger()?.unwrap_or_default();
        Ok(Some(train_status(&ledger, &train, now)))
    }

    /// Send the train now ("ship it"). A person or the integrator may ask; the integrator
    /// still promotes only an exact green staged tip. A departure that is already open is
    /// returned unchanged, so repeating the command does nothing.
    pub fn train_depart(
        &self,
        now: i64,
        requested_by: Option<&str>,
        reason: Option<&str>,
    ) -> Result<OpenDeparture, super::CoordinationError> {
        let train = self.release_train()?.ok_or_else(|| {
            super::CoordinationError::Conflict(
                "the project's development strategy has no release train".into(),
            )
        })?;
        check_departure_text(requested_by, reason).map_err(super::CoordinationError::Conflict)?;
        self.change_batches(|_, ledger| {
            if let Some(open) = open_departure(ledger, &train, now)
                && open.source == DepartureSource::Command
            {
                return Ok(open);
            }
            let mut id = format!("command-{now}");
            let mut suffix = 1;
            while ledger.train_departures.iter().any(|d| d.id == id) {
                suffix += 1;
                id = format!("command-{now}-{suffix}");
            }
            ledger.train_departures.push(TrainDeparture {
                id: id.clone(),
                requested_at: now,
                requested_by: requested_by.map(str::to_owned),
                reason: reason.map(str::to_owned),
            });
            Ok(OpenDeparture {
                id,
                source: DepartureSource::Command,
                at: now,
                coalesced: 0,
            })
        })
    }
}
