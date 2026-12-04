//! Explicit producer replay; never infer a command from public metadata (HS2-TF6AZT).

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use hotsheet_jobs::{JobStore, ProducerFamily, Status};
use serde::{Deserialize, Serialize};

const MAX_RECIPE_BYTES: usize = 65_536;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CommandRecipe {
    version: u32,
    pub command: Vec<OsString>,
    pub cwd: PathBuf,
}

impl CommandRecipe {
    pub fn new(command: Vec<OsString>, cwd: PathBuf, retryable: bool) -> Result<Self> {
        let recipe = Self {
            version: 1,
            command,
            cwd,
        };
        if retryable {
            recipe.validate()?;
        }
        Ok(recipe)
    }

    fn validate(&self) -> Result<()> {
        if self.version != 1
            || !self.cwd.is_absolute()
            || self.command.is_empty()
            || self.command.len() > 128
            || self.command[0].is_empty()
            || self.command.iter().map(|arg| arg.len()).sum::<usize>() > 32_768
        {
            bail!("unsupported or invalid owned Job retry recipe");
        }
        if serde_json::to_vec(self)?.len() > MAX_RECIPE_BYTES {
            bail!("owned Job retry recipe exceeds limit");
        }
        Ok(())
    }

    pub fn save(&self, store: &JobStore, checkout: &str, id: &str) -> Result<()> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).context("encoding private Job retry recipe")?;
        if bytes.len() > MAX_RECIPE_BYTES {
            bail!("owned Job retry recipe exceeds limit");
        }
        let path = recipe_path(store, checkout, id)?;
        let mut temp = hotsheet_cli::job_files::private_job_temp(
            path.parent().context("Job directory missing")?,
        )?;
        temp.write_all(&bytes)?;
        temp.flush()?;
        temp.as_file().sync_all()?;
        hotsheet_sync::files::persist(temp, &path)?;
        #[cfg(unix)]
        File::open(path.parent().context("Job directory missing")?)?.sync_all()?;
        Ok(())
    }

    fn load(store: &JobStore, checkout: &str, id: &str) -> Result<Self> {
        let path = recipe_path(store, checkout, id)?;
        let mut bytes = Vec::new();
        File::open(path)
            .context("owned Job has no readable retry recipe")?
            .take((MAX_RECIPE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_RECIPE_BYTES {
            bail!("owned Job retry recipe exceeds limit");
        }
        // Do not expose parser snippets containing private command arguments.
        let recipe: Self = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid owned Job retry recipe"))?;
        recipe.validate()?;
        Ok(recipe)
    }
}

fn recipe_path(store: &JobStore, checkout: &str, id: &str) -> Result<PathBuf> {
    store.get(checkout, id)?;
    Ok(store
        .checkout_dir(checkout)?
        .join(id)
        .join("command-retry.json"))
}

pub(super) fn retry(home: &Path, args: super::job_report::JobRef) -> Result<()> {
    let checkout = super::jobs::resolve_checkout_id(home, &args.checkout)?;
    let store = JobStore::at(home);
    let old = store.get(&checkout, &args.id)?;
    if !old.capabilities.retry {
        bail!("Job does not support retry");
    }
    if !old.status.is_finished() {
        bail!("only finished Jobs can be retried");
    }
    match old.kind.family {
        ProducerFamily::Owned
            if old.kind.name == "command" || super::job_kind::manifest(&old.kind.name).is_ok() =>
        {
            let recipe = CommandRecipe::load(&store, &checkout, &old.id)?;
            let job = store.retry(&checkout, &old.id)?;
            super::job_run::execute(home, &store, job, recipe, true)
        }
        ProducerFamily::Watch => {
            let job = hotsheet_jobs::retry_ci_watch(&store, &checkout, &old.id)?;
            if !job.status.is_finished() || job.status == Status::Lost {
                super::jobs::ensure_default_monitor(home)?;
            }
            super::jobs::print_json(&super::jobs::job_view(&job, store.now_ms())?)
        }
        _ => bail!("Job producer has no supported restart contract"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_tf6azt_recipe_validation_is_bounded_and_versioned() {
        let cwd = std::env::current_dir().unwrap();
        let mut recipe = CommandRecipe::new(vec!["synthetic".into()], cwd, true).unwrap();
        recipe.version = 2;
        assert!(recipe.validate().is_err());
        recipe.version = 1;
        recipe.cwd = PathBuf::from("relative");
        assert!(recipe.validate().is_err());
        recipe.cwd = std::env::current_dir().unwrap();
        recipe.command = vec!["".into()];
        assert!(recipe.validate().is_err());
        recipe.command = vec!["synthetic".into(); 129];
        assert!(recipe.validate().is_err());
        recipe.command = vec!["x".repeat(32_769).into()];
        assert!(recipe.validate().is_err());
        // Ordinary run does not acquire replay's argument limits.
        assert!(CommandRecipe::new(recipe.command, recipe.cwd, false).is_ok());
    }
}
