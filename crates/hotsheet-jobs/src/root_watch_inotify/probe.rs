//! HS2-HXH32Z: bounded evidence for the synthetic Linux root transition test.

use super::{Identity, Plan, Raw, Registration, Role};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};

const LIMIT: usize = 16;

type RegistrationSample = (
    usize,
    bool,
    Option<Identity>,
    Option<Identity>,
    usize,
    Option<i32>,
    bool,
);

#[derive(Default)]
struct Samples {
    registrations: VecDeque<RegistrationSample>,
    masks: VecDeque<(usize, Option<Role>, u32)>,
    reports: VecDeque<(usize, usize, Option<Identity>, bool)>,
    report_count: usize,
}

#[derive(Clone)]
pub(crate) struct RootWatchProbe {
    samples: Arc<Mutex<Samples>>,
    root_name: OsString,
    parent_name: Option<OsString>,
}

fn remember<Value>(recent: &mut VecDeque<Value>, sample: Value) {
    if recent.len() == LIMIT {
        recent.pop_front();
    }
    recent.push_back(sample);
}

impl RootWatchProbe {
    pub(crate) fn new(root: &Path) -> Self {
        Self {
            samples: Arc::default(),
            root_name: root.file_name().unwrap_or_default().to_owned(),
            parent_name: root.parent().and_then(Path::file_name).map(OsString::from),
        }
    }

    pub(super) fn registration(&self, plan: &Plan, registration: &Registration, current: bool) {
        let above = registration
            .roles
            .values()
            .filter(|&&role| role == Role::Above)
            .count();
        remember(
            &mut self.samples.lock().unwrap().registrations,
            (
                registration.generation,
                plan.anchor_is_parent,
                registration.anchor,
                registration.root,
                above,
                registration.refusal_errno,
                current,
            ),
        );
    }

    pub(super) fn raw(&self, raw: &Raw, registration: &Registration) {
        if raw.name.as_deref().is_some_and(|name| {
            name != self.root_name.as_os_str() && Some(name) != self.parent_name.as_deref()
        }) {
            return;
        }
        remember(
            &mut self.samples.lock().unwrap().masks,
            (
                registration.generation,
                registration.roles.get(&raw.wd).copied(),
                raw.mask,
            ),
        );
    }

    pub(super) fn report(
        &self,
        registration: &Registration,
        identity: Option<Identity>,
        moved: bool,
    ) {
        let mut samples = self.samples.lock().unwrap();
        samples.report_count += 1;
        let ordinal = samples.report_count;
        remember(
            &mut samples.reports,
            (ordinal, registration.generation, identity, moved),
        );
    }

    pub(crate) fn describe(&self) -> String {
        let samples = self.samples.lock().unwrap();
        format!(
            "registrations (generation, parent anchor, anchor ID, root ID, above, refusal errno, current) {:?}; masks (generation, role, mask) {:?}; reports (ordinal, generation, root ID, moved) {:?}",
            samples.registrations, samples.masks, samples.reports,
        )
    }
}
