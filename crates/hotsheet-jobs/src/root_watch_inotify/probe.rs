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

    pub(crate) fn reports_registration(
        &self,
        ordinal: usize,
        parent: Option<Identity>,
        root: Option<Identity>,
    ) -> bool {
        let samples = self.samples.lock().unwrap();
        let Some(&(_, generation, _, _)) = samples
            .reports
            .iter()
            .find(|&&(number, _, identity, _)| number == ordinal && identity == root)
        else {
            return false;
        };
        samples.registrations.iter().any(
            |&(registered, anchor_is_parent, anchor, watched_root, _, _, current)| {
                registered == generation
                    && current
                    && anchor_is_parent == parent.is_some()
                    && (parent.is_none() || anchor == parent)
                    && watched_root == root
            },
        )
    }

    pub(crate) fn describe(&self) -> String {
        let samples = self.samples.lock().unwrap();
        format!(
            "registrations (generation, parent anchor, anchor ID, root ID, above, refusal errno, current) {:?}; masks (generation, role, mask) {:?}; reports (ordinal, generation, root ID, moved) {:?}",
            samples.registrations, samples.masks, samples.reports,
        )
    }
}

#[test]
fn hs2_hxh32z_rearm_rejects_delayed_removal_and_unregistered_roots() {
    let probe = RootWatchProbe::new(Path::new("projects/store.hs2"));
    let parent = (1, 2);
    let root = (1, 3);
    {
        let mut samples = probe.samples.lock().unwrap();
        samples.registrations.extend([
            (5, true, Some(parent), Some(root), 4, None, true),
            (6, true, Some(parent), None, 4, None, true),
            (7, false, Some((1, 1)), None, 3, None, true),
            (8, true, Some(parent), None, 4, None, true),
            (9, true, Some(parent), Some(root), 4, None, true),
        ]);
        samples.reports.extend([
            (4, 5, Some(root), true),
            (5, 6, None, true),
            (6, 7, None, true),
            (7, 8, Some(root), true),
            (8, 9, Some(root), true),
        ]);
    }

    assert!(!probe.reports_registration(5, None, None));
    assert!(probe.reports_registration(6, None, None));
    for ordinal in 5..=7 {
        assert!(!probe.reports_registration(ordinal, Some(parent), Some(root)));
    }
    assert!(!probe.reports_registration(8, Some((1, 4)), Some(root)));
    assert!(probe.reports_registration(8, Some(parent), Some(root)));
}
