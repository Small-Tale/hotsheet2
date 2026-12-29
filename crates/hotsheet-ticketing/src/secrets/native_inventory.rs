//! HS2-R7Y4H0: metadata-only inventory of this app's native credential-store items.
//!
//! Early test runs, before HS2-SFVWN5 and HS2-XTQHPK isolated tests from the OS store,
//! left native items behind: one `permission-rules-v3-<hash>` item per disposable rules
//! file, plus a code-hash partition on the machine master for every test binary that
//! read it. This module names each item's family from its account name alone and says
//! whether this machine home holds an encrypted envelope for it. It never reads, copies
//! or prints a secret value.

use std::path::Path;

/// What kind of native item an account name denotes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NativeItemFamily {
    /// `machine-secrets-v1-master`: the one item current builds need.
    MachineMaster,
    /// `machine-secrets-v1-rotation`: present only while a rotation is unfinished.
    MachineRotation,
    /// `permission-rules-v3-<hash>`: per-file keys from before the v4 vault. Every v3
    /// rules file is rewritten as v4 on its first load (HS2-1S4QEX), so a remaining
    /// item is either already consumed or belongs to a deleted test directory.
    PermissionRulesV3,
    /// `permission-rules-v4-master-<hash>`: a vault master stored natively before
    /// machine envelopes (HS2-5A6JNS).
    PermissionMasterV4,
    /// Any other account: a legacy per-account provider key or an unknown name.
    Legacy,
}

impl NativeItemFamily {
    pub const ALL: [Self; 5] = [
        Self::MachineMaster,
        Self::MachineRotation,
        Self::PermissionRulesV3,
        Self::PermissionMasterV4,
        Self::Legacy,
    ];

    pub fn classify(account: &str) -> Self {
        match account {
            super::machine_secrets::ROOT_ACCOUNT => Self::MachineMaster,
            super::machine_secrets::ROTATION_ACCOUNT => Self::MachineRotation,
            _ if account.starts_with("permission-rules-v3-") => Self::PermissionRulesV3,
            _ if account.starts_with("permission-rules-v4-master-") => Self::PermissionMasterV4,
            _ => Self::Legacy,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MachineMaster => "machine master",
            Self::MachineRotation => "unfinished master rotation",
            Self::PermissionRulesV3 => "permission rules v3 (legacy)",
            Self::PermissionMasterV4 => "permission vault master (legacy)",
            Self::Legacy => "provider key or other (legacy)",
        }
    }

    /// The master items are never envelope-backed; only the rest can be migrated.
    pub fn migratable(self) -> bool {
        !matches!(self, Self::MachineMaster | Self::MachineRotation)
    }
}

/// One native item, described by metadata only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeItem {
    pub account: String,
    pub family: NativeItemFamily,
    /// This machine home holds an envelope for the account, so the native copy is a
    /// migrated leftover that `key master-cleanup-legacy` removes.
    pub has_envelope: bool,
}

impl NativeItem {
    pub fn describe(account: String, home: &Path) -> Self {
        let family = NativeItemFamily::classify(&account);
        let has_envelope =
            family.migratable() && super::machine_secrets::envelope_exists(home, &account);
        Self {
            account,
            family,
            has_envelope,
        }
    }
}

/// Per-family counts for the summary the CLI prints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FamilyCount {
    pub total: usize,
    pub with_envelope: usize,
}

pub fn summarize(items: &[NativeItem]) -> Vec<(NativeItemFamily, FamilyCount)> {
    NativeItemFamily::ALL
        .into_iter()
        .map(|family| {
            let mut count = FamilyCount::default();
            for item in items.iter().filter(|item| item.family == family) {
                count.total += 1;
                count.with_envelope += usize::from(item.has_envelope);
            }
            (family, count)
        })
        .collect()
}

/// Families `key native-prune` may delete. Only the v3 permission keys qualify: they
/// open nothing once their file is v4, and their account hashes name temp paths that
/// cannot be checked, so a family-wide, explicitly requested delete is the only path.
pub fn prunable(family: NativeItemFamily) -> bool {
    family == NativeItemFamily::PermissionRulesV3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_r7y4h0_account_names_classify_into_families() {
        use NativeItemFamily::*;
        for (account, family) in [
            ("machine-secrets-v1-master", MachineMaster),
            ("machine-secrets-v1-rotation", MachineRotation),
            ("permission-rules-v3-0a1b", PermissionRulesV3),
            ("permission-rules-v4-master-0a1b", PermissionMasterV4),
            ("synthetic-provider", Legacy),
            ("permission-rules-v5-0a1b", Legacy),
            ("", Legacy),
        ] {
            assert_eq!(NativeItemFamily::classify(account), family, "{account}");
        }
        assert!(prunable(PermissionRulesV3));
        for family in [MachineMaster, MachineRotation, PermissionMasterV4, Legacy] {
            assert!(!prunable(family), "{family:?}");
        }
    }

    #[test]
    fn hs2_r7y4h0_envelope_state_and_summary_counts() {
        let home = tempfile::tempdir().unwrap();
        assert!(!super::super::machine_secrets::envelope_exists(
            home.path(),
            "synthetic-provider"
        ));
        let directory = home.path().join("machine-secrets");
        std::fs::create_dir(&directory).unwrap();
        for account in ["synthetic-provider", "machine-secrets-v1-master"] {
            std::fs::write(
                super::super::machine_secrets::envelope_file(&directory, account),
                "{}",
            )
            .unwrap();
        }
        let items: Vec<_> = [
            "machine-secrets-v1-master",
            "synthetic-provider",
            "synthetic-other",
            "permission-rules-v3-01",
            "permission-rules-v3-02",
        ]
        .into_iter()
        .map(|account| NativeItem::describe(account.into(), home.path()))
        .collect();
        // The master is never envelope-backed, even if a file of that name exists.
        assert!(!items[0].has_envelope);
        assert!(items[1].has_envelope);
        assert!(!items[2].has_envelope);
        let summary = summarize(&items);
        assert_eq!(summary.len(), NativeItemFamily::ALL.len());
        let count = |family| summary.iter().find(|(f, _)| *f == family).unwrap().1;
        assert_eq!(
            count(NativeItemFamily::MachineMaster),
            FamilyCount {
                total: 1,
                with_envelope: 0
            }
        );
        assert_eq!(
            count(NativeItemFamily::Legacy),
            FamilyCount {
                total: 2,
                with_envelope: 1
            }
        );
        assert_eq!(count(NativeItemFamily::PermissionRulesV3).total, 2);
        assert_eq!(count(NativeItemFamily::MachineRotation).total, 0);
        assert!(summarize(&[]).iter().all(|(_, count)| count.total == 0));
    }
}
