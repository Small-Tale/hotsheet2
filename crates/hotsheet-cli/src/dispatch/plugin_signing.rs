//! `hotsheet-cli plugin sign`, `plugin verify-signature` and `plugin key …`: the headless
//! path for author signatures on code-bearing plugins (HS2-A14SKY, docs/38 §38.7.1).
//! `verify-signature` answers with the same review consent shows in `plugin install` and
//! `plugin trust`, and `GET /plugins` reports.

use std::path::Path;

use anyhow::{Context, Result, bail};
use hotsheet_plugin_host::TrustStore;
use hotsheet_plugin_host::signature;
use hotsheet_plugin_host::trust::PinState;

use super::PluginKeyCmd;

fn store() -> TrustStore {
    TrustStore::new(&hotsheet_plugins::hotsheet_home())
}

pub(super) fn sign(dir: &Path, key: &Path) -> Result<()> {
    let key = signature::load_key(key).map_err(anyhow::Error::msg)?;
    let signer = signature::sign(dir, &key, time::OffsetDateTime::now_utc())
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("signing {}", dir.display()))?;
    println!(
        "Signed {} as {} ({})",
        dir.display(),
        signer.fingerprint,
        signer.key_expires_at.as_deref().map_or_else(
            || "key has no expiry".to_string(),
            |at| format!("key expires {at}")
        )
    );
    Ok(())
}

pub(super) fn verify(dir: &Path, json: bool) -> Result<()> {
    let manifest = hotsheet_plugin_host::code_plugin::read_source(dir)?;
    let review = store()
        .review(&manifest.id, dir)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let signer = &review.signer;
    let refusal = signer
        .refusal(&manifest.id)
        .or_else(|| signer.signer_change(&manifest.id));
    if json {
        let pinned = match &signer.pin {
            PinState::Changed { pinned } => Some(pinned.fingerprint.clone()),
            PinState::Matches => signer.signer().map(|s| s.fingerprint.clone()),
            _ => None,
        };
        let value = serde_json::json!({
            "id": manifest.id,
            "digest": review.digest,
            "state": signer.state(),
            "fingerprint": signer.signer().map(|s| s.fingerprint.clone()),
            "key_expires_at": signer.key_expires_at,
            "signed_at": signer.signer().map(|s| s.signed_at.clone()),
            "pinned": pinned,
            "provenance": signer.provenance(),
            "detail": signer.describe(&manifest.id),
            "refusal": refusal.as_ref().map(ToString::to_string),
        });
        println!("{value}");
    } else {
        println!("  id:           {}", manifest.id);
        println!("  provenance:   {}", signer.provenance());
        println!("  signer:       {}", signer.describe(&manifest.id));
        println!("  digest:       {}", review.digest);
    }
    match refusal {
        Some(refusal) => bail!("{refusal}"),
        None => Ok(()),
    }
}

pub(super) fn key(cmd: PluginKeyCmd) -> Result<()> {
    match cmd {
        PluginKeyCmd::Generate { out, expires } => {
            let expires = expires
                .as_deref()
                .map(signature::parse_time)
                .transpose()
                .map_err(anyhow::Error::msg)?;
            if let Some(at) = expires
                && at <= time::OffsetDateTime::now_utc()
            {
                bail!("--expires is in the past");
            }
            let fingerprint = signature::generate_key(&out, expires).map_err(anyhow::Error::msg)?;
            println!("Wrote signing key {fingerprint} to {}", out.display());
            println!("Keep this file private; anyone holding it can sign as you.");
        }
        PluginKeyCmd::List { json } => {
            let store = store();
            let pins = store.pins().map_err(|e| anyhow::anyhow!("{e}"))?;
            let revoked = store.revoked_keys().map_err(|e| anyhow::anyhow!("{e}"))?;
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "pins": pins.iter().map(|(id, pin)| serde_json::json!({
                            "plugin": id,
                            "fingerprint": pin.fingerprint,
                            "key_expires_at": pin.key_expires_at,
                            "revoked": revoked.contains_key(&pin.fingerprint),
                        })).collect::<Vec<_>>(),
                        "revoked": revoked.iter().map(|(fp, key)| serde_json::json!({
                            "fingerprint": fp,
                            "revoked_at": key.revoked_at,
                        })).collect::<Vec<_>>(),
                    })
                );
                return Ok(());
            }
            if pins.is_empty() && revoked.is_empty() {
                println!("No pinned signers or revoked keys.");
            }
            for (id, pin) in &pins {
                println!(
                    "pinned   {id:<20} {}{}{}",
                    pin.fingerprint,
                    pin.key_expires_at
                        .as_deref()
                        .map(|at| format!(" (expires {at})"))
                        .unwrap_or_default(),
                    if revoked.contains_key(&pin.fingerprint) {
                        " [revoked]"
                    } else {
                        ""
                    }
                );
            }
            for (fingerprint, key) in &revoked {
                println!("revoked  {fingerprint} at {}", key.revoked_at);
            }
        }
        PluginKeyCmd::Revoke { fingerprint } => {
            let fresh = store()
                .revoke_key(&fingerprint)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            if fresh {
                println!("Revoked {fingerprint} on this machine.");
            } else {
                println!("{fingerprint} was already revoked.");
            }
        }
    }
    Ok(())
}
