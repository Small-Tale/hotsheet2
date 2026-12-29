//! HS2-R7Y4H0: `key native-items` and `key native-prune`, the headless path for finding and
//! removing stale native credential-store items. Both read item metadata only.

use anyhow::Result;
use hotsheet_ticketing::secrets::native_inventory::{self, NativeItem, NativeItemFamily};

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum PruneFamily {
    /// Legacy `permission-rules-v3-*` keys, including leftovers from early test runs.
    PermissionRulesV3,
}

impl PruneFamily {
    fn family(self) -> NativeItemFamily {
        match self {
            Self::PermissionRulesV3 => NativeItemFamily::PermissionRulesV3,
        }
    }
}

pub(crate) fn items(accounts: bool) -> Result<()> {
    let items = hotsheet_ticketing::secrets::native_inventory()?;
    print!("{}", render_items(&items, accounts));
    Ok(())
}

pub(crate) fn prune(family: PruneFamily, delete: bool) -> Result<()> {
    let family = family.family();
    let targets: Vec<_> = hotsheet_ticketing::secrets::native_inventory()?
        .into_iter()
        .filter(|item| item.family == family)
        .collect();
    if !delete {
        println!(
            "{} {} item(s) would be removed. Rerun with --delete to remove them; values are never read.",
            targets.len(),
            family.label()
        );
        return Ok(());
    }
    let mut removed = 0;
    for item in &targets {
        removed += usize::from(hotsheet_ticketing::secrets::prune_native_item(
            &item.account,
        )?);
    }
    println!("Removed {removed} {} item(s).", family.label());
    Ok(())
}

fn render_items(items: &[NativeItem], accounts: bool) -> String {
    let mut out = String::from(
        "Native credential-store items for com.smalltale.hotsheet2 (metadata only; no values read):\n",
    );
    let summary = native_inventory::summarize(items);
    for (family, count) in &summary {
        if family.migratable() {
            out.push_str(&format!(
                "  {}: {} ({} migrated to an envelope in this machine home)",
                family.label(),
                count.total,
                count.with_envelope
            ));
            out.push('\n');
        } else {
            out.push_str(&format!("  {}: {}", family.label(), count.total));
            out.push('\n');
        }
        if accounts {
            for item in items.iter().filter(|item| item.family == *family) {
                out.push_str(&format!("    {}", item.account));
                out.push('\n');
            }
        }
    }
    let count = |family| {
        summary
            .iter()
            .find(|(candidate, _)| *candidate == family)
            .map_or(0, |(_, count)| count.total)
    };
    let migrated: usize = summary.iter().map(|(_, count)| count.with_envelope).sum();
    let v3 = count(NativeItemFamily::PermissionRulesV3);
    if migrated > 0 {
        out.push_str(&format!("Next: `hotsheet key master-export --output <backup>`, then `hotsheet key master-cleanup-legacy --backup <backup>` removes the {migrated} migrated item(s)."));
        out.push('\n');
    }
    if v3 > 0 {
        out.push_str(&format!("Next: `hotsheet key native-prune --family permission-rules-v3` previews removing the {v3} legacy permission item(s)."));
        out.push('\n');
    }
    if count(NativeItemFamily::MachineMaster) > 0 {
        out.push_str(
            "To reset the machine master's access list, see \"Stale native items\" in docs/04-core-server-cli.md.\n",
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(account: &str, family: NativeItemFamily, has_envelope: bool) -> NativeItem {
        NativeItem {
            account: account.into(),
            family,
            has_envelope,
        }
    }

    #[test]
    fn hs2_r7y4h0_listing_counts_families_and_hides_accounts_by_default() {
        let items = [
            item(
                "machine-secrets-v1-master",
                NativeItemFamily::MachineMaster,
                false,
            ),
            item(
                "permission-rules-v3-01",
                NativeItemFamily::PermissionRulesV3,
                false,
            ),
            item(
                "permission-rules-v3-02",
                NativeItemFamily::PermissionRulesV3,
                true,
            ),
            item("synthetic-provider", NativeItemFamily::Legacy, true),
        ];
        let text = render_items(&items, false);
        assert!(text.contains("  machine master: 1\n"));
        assert!(text.contains("  permission rules v3 (legacy): 2 (1 migrated"));
        assert!(text.contains("  provider key or other (legacy): 1 (1 migrated"));
        assert!(text.contains("  unfinished master rotation: 0\n"));
        assert!(text.contains("removes the 2 migrated item(s)"));
        assert!(text.contains("removing the 2 legacy permission item(s)"));
        assert!(text.contains("Stale native items"));
        assert!(!text.contains("synthetic-provider"));
        assert!(!text.contains("permission-rules-v3-01"));

        let listed = render_items(&items, true);
        assert!(listed.contains("    synthetic-provider\n"));
        assert!(listed.contains("    permission-rules-v3-01\n"));
    }

    #[test]
    fn hs2_r7y4h0_empty_listing_offers_no_next_steps() {
        let text = render_items(&[], false);
        assert!(!text.contains("Next:"));
        assert!(!text.contains("Stale native items"));
        assert!(text.contains("  machine master: 0\n"));
    }
}
