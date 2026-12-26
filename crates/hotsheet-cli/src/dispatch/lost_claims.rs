//! Telling a CLI worker that a sync gave its claim to another machine (HS2-0M383C,
//! `docs/36-resource-claims.md` §36.14).
//!
//! After a pulling sync, `claim_gate::reconcile` records each claim this host lost. A live
//! terminal session is told by the server's push (HS2-1639Q0), but a worker that only runs
//! `hotsheet-cli` has no terminal. Before a ticket or claim command runs, the workers it names
//! read their own pending conflicts; each prints once to stderr and is then acknowledged.

use std::path::Path;

use hotsheet_model::AttachmentActorRole;
use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::claim_gate::{conflict_message, take_worker_conflicts};

use super::Group;
use crate::Cmd;

/// The worker ids a command names: its `--worker`, else `HOTSHEET_WORKER_ID` (`env_worker`),
/// plus an AI actor's id, which agents set to their worker id. Blank ids are dropped.
pub(crate) fn named_workers(
    cmd: &Cmd,
    actor: Option<&MutationActor>,
    env_worker: Option<String>,
) -> Vec<String> {
    let flag = match cmd {
        Cmd::Claim { worker, .. }
        | Cmd::ClaimNext { worker, .. }
        | Cmd::Release { worker, .. }
        | Cmd::Renew { worker, .. } => worker.clone(),
        Cmd::ClaimRun { worker, .. } => Some(worker.clone()),
        _ => None,
    };
    let actor = actor
        .filter(|actor| actor.role == AttachmentActorRole::Ai)
        .and_then(|actor| actor.id.clone());
    let mut workers = Vec::new();
    for id in [flag.or(env_worker), actor].into_iter().flatten() {
        let id = id.trim().to_owned();
        if !id.is_empty() && !workers.contains(&id) {
            workers.push(id);
        }
    }
    workers
}

/// Whether `cmd` reads the named workers' lost claims first: a ticket or claim command on a
/// resolved store. `claim-next --checkout` names a project, not `-C`, so it is left out.
pub(crate) fn applies(cmd: &Cmd) -> bool {
    matches!(cmd.group(), Group::Tickets | Group::Claims)
        && cmd.resolves_store_path()
        && !matches!(
            cmd,
            Cmd::ClaimNext {
                checkout: Some(_),
                ..
            } | Cmd::MergeDriver { .. }
        )
}

/// The messages for `workers`' pending lost claims in the store at `path`, acknowledged as
/// they are returned. A path that is not a store has none.
pub(crate) fn take_messages(path: &Path, workers: &[String]) -> Vec<String> {
    if workers.is_empty() {
        return Vec::new();
    }
    let Ok(store) = FsStore::open_without_maintenance(path) else {
        return Vec::new();
    };
    let workers: Vec<&str> = workers.iter().map(String::as_str).collect();
    take_worker_conflicts(&store, &workers)
        .iter()
        .map(conflict_message)
        .collect()
}

/// Print each pending lost claim of the workers `cmd` names, once, before it runs.
pub(crate) fn warn(cmd: &Cmd, path: &Path, actor: Option<&MutationActor>) {
    if !applies(cmd) {
        return;
    }
    let workers = named_workers(cmd, actor, std::env::var("HOTSHEET_WORKER_ID").ok());
    let messages = take_messages(path, &workers);
    for message in &messages {
        eprintln!("warning: {message}");
    }
    // HS2-1C77H7: reading a loss cleared its Claim lost standing. Ask the running host for a
    // prompt pass, which announces the cleared standing to open clients; without a host, or
    // when it refuses, its next regular pass does. The warning above already told the worker.
    if !messages.is_empty() {
        hotsheet_cli::sync_kick::request_host_sync(&hotsheet_plugins::hotsheet_home(), path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn cmd(args: &[&str]) -> Cmd {
        let mut argv = vec!["hotsheet-cli"];
        argv.extend_from_slice(args);
        crate::Cli::try_parse_from(argv).expect("parse").command
    }

    fn ai(id: &str) -> MutationActor {
        MutationActor::parse("ai", Some(id.into())).expect("actor")
    }

    #[test]
    fn hs2_0m383c_a_command_names_its_flag_env_and_ai_actor_workers() {
        // The full debug clap tree exceeds the default test thread stack (HS2-H0MF53).
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(check_named_workers)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_named_workers() {
        let renew = cmd(&["renew", "HS-1", "--worker", "w1"]);
        assert_eq!(named_workers(&renew, None, Some("env".into())), ["w1"]);
        assert_eq!(
            named_workers(&renew, Some(&ai("w1")), None),
            ["w1"],
            "one identity is named once"
        );
        let edit = cmd(&["edit", "HS-1", "--status", "started"]);
        assert_eq!(named_workers(&edit, None, Some("env".into())), ["env"]);
        assert_eq!(
            named_workers(&edit, Some(&ai("agent")), Some(" ".into())),
            ["agent"]
        );
        let human = MutationActor::parse("human", Some("person".into())).unwrap();
        assert!(named_workers(&edit, Some(&human), None).is_empty());
        assert!(applies(&edit));
        assert!(applies(&renew));
        assert!(!applies(&cmd(&["claim-next", "--checkout", "."])));
        assert!(!applies(&cmd(&["init"])));
    }
}
