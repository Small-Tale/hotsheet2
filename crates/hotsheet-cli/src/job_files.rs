//! Private producer sidecars have a different writer lifetime from Job snapshots.
use std::io;
use std::path::Path;

/// Core `.tmp` snapshots are protected by the checkout lock and swept during
/// reconciliation. Private producer writers do not hold that lock. Their staging
/// files must survive a concurrent sweep; whole-Job retention bounds abandoned
/// sidecars instead (HS2-2PZ38N). NamedTempFile retains owner-only permissions.
pub fn private_job_temp(directory: &Path) -> io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(".private-job-")
        .tempfile_in(directory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_jobs::{
        Acquire, ActiveStatus, Capabilities, FinalStatus, JobKind, JobStore, ManualClock, NewJob,
        NoProbe, Outcome, ProducerFamily, SequenceIds, StoreConfig,
    };
    use std::io::Write;
    use std::sync::Arc;

    #[test]
    fn hs2_2pz38n_private_staging_survives_a_sweep_and_retires_with_the_job() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::at(1_000));
        let store = JobStore::with(
            home.path(),
            clock.clone(),
            Arc::new(SequenceIds::default()),
            StoreConfig {
                retain_succeeded_ms: 10,
                ..StoreConfig::default()
            },
        );
        let job = store
            .create(NewJob {
                checkout_id: "synthetic".into(),
                title: "Synthetic sidecars".into(),
                job_key: "synthetic".into(),
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "synthetic".into(),
                },
                capabilities: Capabilities::default(),
                ticket: None,
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let dir = store.checkout_dir("synthetic").unwrap().join(&job.id);
        for name in ["producer-control.json", "command-retry.json"] {
            let mut temp = private_job_temp(&dir).unwrap();
            temp.write_all(b"synthetic private bytes").unwrap();
            temp.as_file().sync_all().unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    temp.as_file().metadata().unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
            store.reconcile("synthetic", &NoProbe).unwrap();
            hotsheet_sync::files::persist(temp, dir.join(name)).unwrap();
            assert_eq!(
                std::fs::read(dir.join(name)).unwrap(),
                b"synthetic private bytes"
            );
        }
        let abandoned = private_job_temp(&dir)
            .unwrap()
            .into_temp_path()
            .keep()
            .unwrap();
        let (_, token) = store
            .acquire(
                "synthetic",
                &job.id,
                Acquire {
                    owner: "synthetic".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap();
        store
            .finish(
                "synthetic",
                &job.id,
                &token,
                FinalStatus::Succeeded,
                Outcome {
                    summary: None,
                    refs: Default::default(),
                },
            )
            .unwrap();
        clock.advance(10);
        store.reconcile("synthetic", &NoProbe).unwrap();
        assert!(!dir.exists());
        assert!(!abandoned.exists());
    }
}
