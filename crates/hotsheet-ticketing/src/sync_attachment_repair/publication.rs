//! Verify the exact remote and one branch the normal store sync would publish.

use super::{AttachmentRepairError, Result, object_id, read_git, unavailable};
use crate::git;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

const ROUTE: &str = "Normal sync must publish exactly one fast-forward branch to the reviewed upstream. Review the store's Git push configuration before retrying.";

// URLs may embed credentials. Neither the review's JSON nor a Debug message exposes them.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Publication {
    fetch: String,
    push: String,
    managed: bool,
}

impl std::fmt::Debug for Publication {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Publication")
            .finish_non_exhaustive()
    }
}

type AdvertisedRefs = BTreeMap<String, String>;

impl Publication {
    pub(super) fn fingerprint(&self) -> String {
        let mut digest = Sha256::new();
        for input in [&self.fetch, &self.push] {
            digest.update((input.len() as u64).to_le_bytes());
            digest.update(input.as_bytes());
        }
        digest.update([u8::from(self.managed)]);
        format!("{:x}", digest.finalize())
    }

    pub(super) fn validate_history(&self, root: &Path) -> Result<()> {
        if self.managed && crate::sync_managed::check_replay(root).is_err() {
            return unavailable(
                "This store's protected publication check could not verify the exact outgoing commits. Keep the originals and arrange a separately reviewed repair through the protected workflow.",
            );
        }
        Ok(())
    }

    pub(super) fn safe_destination(&self) -> String {
        if Path::new(&self.push).is_absolute() {
            return String::from("Local Git repository");
        }
        if let Ok(mut url) = url::Url::parse(&self.push)
            && matches!(url.scheme(), "https" | "http" | "ssh" | "git" | "file")
        {
            if url.scheme() == "file" {
                return String::from("Local Git repository");
            }
            if url.set_password(None).is_err() || url.set_username("").is_err() {
                return String::from("Configured Git repository");
            }
            url.set_query(None);
            url.set_fragment(None);
            return url.to_string();
        }
        if !self.push.contains("://")
            && let Some((host, path)) = self.push.split_once(':')
            && !host.contains(['/', '\\'])
            && !path.starts_with(':')
        {
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            return format!("{host}:{path}");
        }
        String::from("Configured Git repository")
    }

    pub(super) fn refs(
        &self,
        root: &Path,
        remote: &str,
    ) -> Result<(AdvertisedRefs, AdvertisedRefs)> {
        let fetched = refs(read_git(
            root,
            &["ls-remote", "--refs", "--", remote],
            "Could not read the upstream refs. Restore access and refresh sync before reviewing a repair.",
        )?)?;
        let pushed = if self.fetch == self.push {
            fetched.clone()
        } else {
            // Pin the reviewed effective URL under a unique temporary spelling. A raw
            // second pass through Git's URL rewriting could resolve a different remote.
            let alias = format!("hotsheet-attachment-push://{}", hotsheet_model::Ulid::new());
            let output = git::run(git::command_in(root)
                .args(["ls-remote", "--refs", "--", &alias])
                .env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", format!("url.{}.insteadOf", self.push))
                .env("GIT_CONFIG_VALUE_0", &alias))
                .map_err(|_| AttachmentRepairError::Unavailable(
                    "Could not verify refs at the Git publication destination. Restore access and refresh sync before reviewing a repair.",
                ))?;
            refs(String::from_utf8(output.stdout).map_err(|_| {
                AttachmentRepairError::Unavailable(
                    "Could not read the Git publication destination's refs.",
                )
            })?)?
        };
        Ok((fetched, pushed))
    }
}

fn refs(listing: String) -> Result<AdvertisedRefs> {
    listing
        .lines()
        .map(|line| {
            let (oid, name) = line
                .split_once('\t')
                .filter(|(oid, name)| object_id(oid) && name.starts_with("refs/"))
                .ok_or(AttachmentRepairError::Unavailable(
                    "The Git remote advertised an invalid ref. The local store has not changed.",
                ))?;
            Ok((name.to_owned(), oid.to_owned()))
        })
        .collect()
}

fn optional_config(root: &Path, flags: &[&str], key: &str) -> Result<Option<String>> {
    let mut args = vec!["config", "--null"];
    args.extend_from_slice(flags);
    args.push(key);
    let finding = git::completed(git::run_at(root, &args))?;
    if finding.status.code() == Some(1) && finding.stdout.is_empty() && finding.stderr.is_empty() {
        return Ok(None);
    }
    if !finding.status.success() {
        return unavailable(ROUTE);
    }
    let text =
        String::from_utf8(finding.stdout).map_err(|_| AttachmentRepairError::Unavailable(ROUTE))?;
    Ok(Some(
        text.strip_suffix('\0')
            .ok_or(AttachmentRepairError::Unavailable(ROUTE))?
            .to_owned(),
    ))
}

fn legacy_destination(root: &Path, branch: &str, remote: &str, remote_ref: &str) -> Result<()> {
    let target = read_git(
        root,
        &["for-each-ref", "--format=%(push:remotename)", branch],
        ROUTE,
    )?;
    let mirror = optional_config(
        root,
        &["--type=bool", "--get"],
        &format!("remote.{remote}.mirror"),
    )?;
    let follow_tags = optional_config(root, &["--type=bool", "--get"], "push.followTags")?;
    if target.trim() != remote
        || mirror.as_deref() == Some("true")
        || follow_tags.as_deref() == Some("true")
    {
        return unavailable(ROUTE);
    }
    let configured = optional_config(root, &["--get-all"], &format!("remote.{remote}.push"))?;
    if let Some(refspec) = configured {
        let (source, destination) = refspec.split_once(':').unwrap_or((&refspec, &refspec));
        if (source == "HEAD" || source == branch) && destination == remote_ref {
            return Ok(());
        }
        return unavailable(ROUTE);
    }
    let mode = optional_config(root, &["--get"], "push.default")?;
    match mode
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
        .unwrap_or("simple")
    {
        "upstream" | "tracking" => Ok(()),
        "current" | "simple" if branch == remote_ref => Ok(()),
        _ => unavailable(ROUTE),
    }
}

fn single_url(raw: &str) -> Result<&str> {
    let mut lines = raw.lines();
    let Some(url) = lines.next().filter(|url| !url.is_empty()) else {
        return unavailable(ROUTE);
    };
    if lines.next().is_some() {
        return unavailable(ROUTE);
    }
    Ok(url)
}

pub(super) fn review(
    root: &Path,
    branch: &str,
    remote: &str,
    remote_ref: &str,
) -> Result<Publication> {
    let fetch = read_git(root, &["remote", "get-url", "--all", remote], ROUTE)?;
    let push = read_git(
        root,
        &["remote", "get-url", "--push", "--all", remote],
        ROUTE,
    )?;
    let fetch = single_url(&fetch)?;
    let push = single_url(&push)?;
    let managed = crate::sync_managed::requires_guarded_sync(root);
    if managed {
        if remote != "origin" || fetch != push {
            return unavailable(
                "This store's protected publication check could not verify the configured origin destination. Keep the originals and arrange a separately reviewed repair through the protected workflow.",
            );
        }
    } else {
        legacy_destination(root, branch, remote, remote_ref)?;
    }
    Ok(Publication {
        fetch: fetch.to_owned(),
        push: push.to_owned(),
        managed,
    })
}
