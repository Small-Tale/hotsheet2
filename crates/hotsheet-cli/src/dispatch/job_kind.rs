//! Declarative owned-process specializations (HS2-YD292M).

use std::collections::BTreeMap;
use std::ffi::OsString;

use anyhow::{Result, bail};
use hotsheet_jobs::{Capabilities, JobUpdate, ProducerFamily, Step, StepStatus};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const PREFIX: &str = "HOTSHEET_JOB_V1 ";
const MAX_SUITES: usize = 512;
const MAX_CASES: usize = 65_536;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub id: String,
    display_name: String,
    family: ProducerFamily,
    parser: String,
    job_key: String,
    pub capabilities: Capabilities,
}

pub(super) fn manifest(id: &str) -> Result<Manifest> {
    let source = match id {
        "check" => include_str!("../../../../plugins/shared/job-kinds/check/manifest.toml"),
        "vitest" => include_str!("../../../../plugins/shared/job-kinds/vitest/manifest.toml"),
        "playwright" => {
            include_str!("../../../../plugins/shared/job-kinds/playwright/manifest.toml")
        }
        "nextest" => include_str!("../../../../plugins/shared/job-kinds/nextest/manifest.toml"),
        _ => bail!("unsupported owned Job kind"),
    };
    let value: Manifest = toml::from_str(source)?;
    if value.id != id
        || value.display_name.is_empty()
        || value.family != ProducerFamily::Owned
        || !matches!(
            value.parser.as_str(),
            "progress-v1" | "nextest-json-plus-0.1"
        )
        || !value.capabilities.cancel
        || value.capabilities.open_url
    {
        bail!("invalid owned Job kind manifest");
    }
    Ok(value)
}

impl Manifest {
    pub fn key(&self, command: &[OsString]) -> String {
        let mut hash = Sha256::new();
        for arg in command {
            let bytes = arg.as_encoded_bytes();
            hash.update(bytes.len().to_le_bytes());
            hash.update(bytes);
        }
        format!("{}@{:x}", self.job_key, hash.finalize())
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    id: String,
    label: String,
    seq: u64,
    status: StepStatus,
    total: Option<u64>,
    #[serde(default)]
    passed: u64,
    #[serde(default)]
    failed: u64,
    #[serde(default)]
    skipped: u64,
    #[serde(default)]
    eta_ms: Option<u64>,
    #[serde(default)]
    unit: Option<String>,
}

impl Suite {
    fn done(&self) -> Option<u64> {
        self.passed
            .checked_add(self.failed)?
            .checked_add(self.skipped)
    }

    fn step(&self) -> Option<Step> {
        let done = self.done()?;
        if done > 1_000_000
            || self.total.is_some_and(|total| total > 1_000_000)
            || self.eta_ms.is_some_and(|eta| eta > 9_007_199_254_740_991)
        {
            return None;
        }
        let step = Step {
            id: self.id.clone(),
            label: if self.unit.as_deref() == Some("checks") {
                self.label.clone()
            } else {
                let mut end = self.label.len().min(120);
                while !self.label.is_char_boundary(end) {
                    end -= 1;
                }
                format!(
                    "{} ({} passed, {} failed, {} skipped)",
                    &self.label[..end],
                    self.passed,
                    self.failed,
                    self.skipped
                )
            },
            status: self.status,
            done: Some(done),
            total: self.total.filter(|total| *total > 0),
            unit: Some(self.unit.clone().unwrap_or_else(|| "tests".into())),
            weight: 1,
            children: Vec::new(),
        };
        hotsheet_jobs::validate_steps(std::slice::from_ref(&step)).ok()?;
        Some(step)
    }
}

/// A bounded latest snapshot per suite; malformed output never stops the owned command.
pub(super) struct Progress {
    nextest: bool,
    suites: BTreeMap<String, Suite>,
    order: Vec<String>,
    cases: BTreeMap<String, (String, String, u32)>,
    changed: bool,
}

impl Progress {
    pub fn new(kind: &Manifest) -> Self {
        Self {
            nextest: kind.parser == "nextest-json-plus-0.1",
            suites: BTreeMap::new(),
            order: Vec::new(),
            cases: BTreeMap::new(),
            changed: false,
        }
    }

    /// Returns true only for a consumed protocol record; ordinary output remains feed.
    pub fn line(&mut self, line: &str) -> bool {
        if line.len() > hotsheet_jobs::MAX_FEED_LINE_BYTES {
            return false;
        }
        if self.nextest {
            return self.nextest_line(line);
        }
        let Some(body) = line.strip_prefix(PREFIX) else {
            return false;
        };
        let Ok(suite) = serde_json::from_str::<Suite>(body) else {
            return false;
        };
        if suite.step().is_none() {
            return false;
        }
        if let Some(old) = self.suites.get(&suite.id) {
            if suite.seq <= old.seq {
                return true;
            }
        } else if self.suites.len() >= MAX_SUITES {
            return false;
        }
        self.put_suite(suite);
        true
    }

    fn put_suite(&mut self, suite: Suite) {
        if !self.suites.contains_key(&suite.id) {
            self.order.push(suite.id.clone());
        }
        self.suites.insert(suite.id.clone(), suite);
        self.changed = true;
    }

    fn nextest_line(&mut self, line: &str) -> bool {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return false;
        };
        if value["type"] == "suite" && value["event"] == "started" {
            let (Some(crate_name), Some(binary), Some(total)) = (
                value["nextest"]["crate"].as_str(),
                value["nextest"]["test_binary"].as_str(),
                value["test_count"].as_u64(),
            ) else {
                return false;
            };
            let label = format!("{crate_name}::{binary}");
            let id = format!("suite-{:x}", Sha256::digest(label.as_bytes()));
            if label.len() > 200
                || total > 1_000_000
                || (!self.suites.contains_key(&id) && self.suites.len() >= MAX_SUITES)
            {
                return false;
            }
            let mut suite = self.suites.get(&id).cloned().unwrap_or_else(|| Suite {
                id: id.clone(),
                label,
                seq: 0,
                status: StepStatus::Active,
                total: None,
                passed: 0,
                failed: 0,
                skipped: 0,
                eta_ms: None,
                unit: None,
            });
            suite.total = Some(suite.total.unwrap_or(0).max(total));
            if suite.step().is_none() {
                return false;
            }
            self.put_suite(suite);
            return true;
        }
        if value["type"] != "test" {
            return false;
        }
        let (Some(name), Some(event)) = (value["name"].as_str(), value["event"].as_str()) else {
            return false;
        };
        if !matches!(event, "started" | "ok" | "failed" | "ignored") {
            return false;
        }
        let (name, attempt) = name
            .rsplit_once('#')
            .and_then(|(base, suffix)| {
                suffix
                    .parse::<u32>()
                    .ok()
                    .filter(|attempt| *attempt > 1)
                    .map(|attempt| (base, attempt))
            })
            .unwrap_or((name, 1));
        let Some((binary, _)) = name.split_once('$') else {
            return false;
        };
        if binary.is_empty() || binary.len() > 200 || name.len() > 2048 {
            return false;
        }
        let id = format!("suite-{:x}", Sha256::digest(binary.as_bytes()));
        let case = format!("{:x}", Sha256::digest(name.as_bytes()));
        if !self.suites.contains_key(&id) && self.suites.len() >= MAX_SUITES {
            return false;
        }
        let previous = self.cases.get(&case);
        if previous.is_some_and(|(_, _, previous_attempt)| attempt < *previous_attempt) {
            return true;
        }
        let old = previous.map(|(_, state, _)| state.as_str());
        if old == Some(event) {
            if let Some(entry) = self.cases.get_mut(&case) {
                entry.2 = attempt;
            }
            return true;
        }
        if event == "started" && old.is_some() {
            return true;
        }
        if old.is_none() && self.cases.len() >= MAX_CASES {
            return false;
        }
        let mut suite = self.suites.get(&id).cloned().unwrap_or_else(|| Suite {
            id: id.clone(),
            label: binary.to_owned(),
            seq: 0,
            status: StepStatus::Active,
            total: None,
            passed: 0,
            failed: 0,
            skipped: 0,
            eta_ms: None,
            unit: None,
        });
        match old {
            Some("ok") => suite.passed -= 1,
            Some("failed") => suite.failed -= 1,
            Some("ignored") => suite.skipped -= 1,
            _ => {}
        }
        match event {
            "ok" => suite.passed += 1,
            "failed" => suite.failed += 1,
            "ignored" => suite.skipped += 1,
            _ => {}
        }
        if suite.step().is_none() {
            return false;
        }
        self.cases
            .insert(case, (id.clone(), event.to_owned(), attempt));
        self.put_suite(suite);
        true
    }

    pub fn update(&mut self) -> Option<JobUpdate> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let mut update = JobUpdate {
            steps: Some(
                self.order
                    .iter()
                    .filter_map(|id| self.suites.get(id).and_then(Suite::step))
                    .collect(),
            ),
            ..JobUpdate::default()
        };
        if let Some(eta) = self.suites.values().filter_map(|suite| suite.eta_ms).max() {
            update.eta = hotsheet_jobs::Change::Set(eta);
        }
        for (name, count) in [
            (
                "passed",
                self.suites.values().map(|s| s.passed).sum::<u64>(),
            ),
            (
                "failed",
                self.suites.values().map(|s| s.failed).sum::<u64>(),
            ),
            (
                "skipped",
                self.suites.values().map(|s| s.skipped).sum::<u64>(),
            ),
        ] {
            update.latest.insert(name.into(), Some(count.to_string()));
        }
        Some(update)
    }

    pub fn finish(&mut self, success: bool, cancelled: bool) {
        for suite in self.suites.values_mut() {
            if matches!(suite.status, StepStatus::Active | StepStatus::Pending) {
                if !self.nextest && (success || suite.status == StepStatus::Pending) {
                    // Exit cannot invent reporter completion or claim an unstarted check failed.
                    continue;
                }
                let unfinished = self
                    .cases
                    .values()
                    .any(|(id, state, _)| id == &suite.id && state == "started");
                let incomplete = unfinished
                    || suite
                        .total
                        .is_some_and(|total| suite.done().is_none_or(|done| done < total));
                suite.status = if cancelled {
                    StepStatus::Cancelled
                } else if !success || suite.failed > 0 || incomplete {
                    StepStatus::Failed
                } else {
                    StepStatus::Succeeded
                };
            }
        }
        self.changed = true;
    }
}

impl hotsheet_launch::owned_job::OwnedProgress for Progress {
    fn line(&mut self, line: &str) -> bool {
        Progress::line(self, line)
    }
    fn update(&mut self) -> Option<JobUpdate> {
        Progress::update(self)
    }
    fn finish(&mut self, success: bool, cancelled: bool) {
        Progress::finish(self, success, cancelled);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suite(seq: u64, passed: u64) -> String {
        format!(
            r#"{PREFIX}{{"id":"suite","label":"Synthetic suite","seq":{seq},"status":"active","total":3,"passed":{passed}}}"#
        )
    }

    #[test]
    fn hs2_yd292m_manifests_and_keys_are_explicit_and_stable() {
        for id in ["check", "vitest", "playwright", "nextest"] {
            let kind = manifest(id).unwrap();
            assert_eq!(kind.id, id);
            assert!(kind.capabilities.cancel && kind.capabilities.retry);
            assert_eq!(
                kind.key(&["a".into(), "bc".into()]),
                kind.key(&["a".into(), "bc".into()])
            );
            assert_ne!(
                kind.key(&["a".into(), "bc".into()]),
                kind.key(&["ab".into(), "c".into()])
            );
        }
        assert!(manifest("../command").is_err());
    }

    #[test]
    fn hs2_yd292m_snapshots_deduplicate_reorder_and_bound_counts() {
        let mut progress = Progress::new(&manifest("vitest").unwrap());
        assert!(progress.line(&suite(2, 2)));
        assert!(progress.line(&suite(1, 1)));
        assert!(progress.line(&suite(2, 1)));
        let update = progress.update().unwrap();
        assert_eq!(update.latest["passed"], Some("2".into()));
        assert!(progress.update().is_none());
        assert!(!progress.line(&suite(3, 4)));
        assert!(!progress.line("HOTSHEET_JOB_V1 {broken"));
        assert!(!progress.line(&"x".repeat(5000)));
        progress.finish(true, false);
        assert_eq!(
            progress.update().unwrap().steps.unwrap()[0].status,
            StepStatus::Active
        );
        progress.finish(false, true);
        assert_eq!(
            progress.update().unwrap().steps.unwrap()[0].status,
            StepStatus::Cancelled
        );
    }

    #[test]
    fn hs2_yd292m_nextest_repeated_suite_boundaries_do_not_double_count() {
        let mut progress = Progress::new(&manifest("nextest").unwrap());
        for line in [
            r#"{"type":"suite","event":"started","test_count":2,"nextest":{"crate":"crate","test_binary":"binary"}}"#,
            r#"{"type":"test","event":"started","name":"crate::binary$case"}"#,
            r#"{"type":"test","event":"failed","name":"crate::binary$case"}"#,
            r#"{"type":"suite","event":"failed","failed":1}"#,
            r#"{"type":"suite","event":"started","test_count":2}"#,
            r#"{"type":"test","event":"started","name":"crate::binary$case"}"#,
            r#"{"type":"test","event":"ok","name":"crate::binary$case"}"#,
            r#"{"type":"test","event":"ok","name":"crate::binary$case"}"#,
            r#"{"type":"test","event":"ignored","name":"crate::binary$skip"}"#,
        ] {
            progress.line(line);
        }
        progress.finish(true, false);
        let update = progress.update().unwrap();
        assert_eq!(update.latest["passed"], Some("1".into()));
        assert_eq!(update.latest["failed"], Some("0".into()));
        assert_eq!(update.latest["skipped"], Some("1".into()));
        let steps = update.steps.unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].total, Some(2));
        assert_eq!(steps[0].status, StepStatus::Succeeded);
    }

    #[test]
    fn hs2_yd292m_native_nextest_retry_suffix_replaces_the_original_case() {
        let mut progress = Progress::new(&manifest("nextest").unwrap());
        for line in [
            r#"{"type":"suite","event":"started","test_count":1,"nextest":{"crate":"synthetic","test_binary":"binary","kind":"lib"}}"#,
            r#"{"type":"test","event":"started","name":"synthetic::binary$case"}"#,
            r#"{"type":"test","event":"ok","name":"synthetic::binary$case#2"}"#,
            r#"{"type":"test","event":"failed","name":"synthetic::binary$case"}"#,
        ] {
            progress.line(line);
        }
        progress.finish(true, false);
        let update = progress.update().unwrap();
        assert_eq!(update.latest["passed"], Some("1".into()));
        assert_eq!(update.latest["failed"], Some("0".into()));
        let step = &update.steps.unwrap()[0];
        assert_eq!(step.total, Some(1));
        assert_eq!(step.status, StepStatus::Succeeded);
    }

    #[test]
    fn hs2_yd292m_missing_cases_and_unstarted_checks_remain_truthful() {
        let mut native = Progress::new(&manifest("nextest").unwrap());
        native.line(r#"{"type":"suite","event":"started","test_count":2,"nextest":{"crate":"synthetic","test_binary":"binary"}}"#);
        native.line(r#"{"type":"test","event":"ok","name":"synthetic::binary$case"}"#);
        native.finish(true, false);
        let step = &native.update().unwrap().steps.unwrap()[0];
        assert_eq!(step.total, Some(2));
        assert_eq!(step.done, Some(1));
        assert_eq!(step.status, StepStatus::Failed);

        let mut gate = Progress::new(&manifest("check").unwrap());
        gate.line(r#"HOTSHEET_JOB_V1 {"id":"later","label":"Synthetic check","seq":1,"status":"pending","total":1,"unit":"checks"}"#);
        gate.finish(false, false);
        assert_eq!(
            gate.update().unwrap().steps.unwrap()[0].status,
            StepStatus::Pending
        );
    }

    #[test]
    fn hs2_yd292m_protocol_keeps_plan_order_and_bounds_suite_memory() {
        let mut progress = Progress::new(&manifest("check").unwrap());
        for index in 0..513 {
            let id = format!("check-{}", 513 - index);
            let line = format!(
                "{PREFIX}{}",
                serde_json::json!({
                    "id": id, "label": "Synthetic check", "seq": 1,
                    "status": "pending", "total": 1, "unit": "checks"
                })
            );
            assert_eq!(progress.line(&line), index < 512);
        }
        let steps = progress.update().unwrap().steps.unwrap();
        assert_eq!(steps.len(), 512);
        assert_eq!(steps[0].id, "check-513");
        assert_eq!(steps[511].id, "check-2");
    }
}
