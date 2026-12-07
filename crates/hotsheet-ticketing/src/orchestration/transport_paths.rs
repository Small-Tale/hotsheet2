//! Shared syntactic routing for orchestration transports.

pub fn is_path(path: &str) -> bool {
    let parts = parts(path);
    matches!(
        parts.as_slice(),
        ["checkouts", _, "orchestration", "targets", ..]
            // HS2-SHH7WW: projects with their sites.
            | ["checkouts", _, "orchestration", "sites"]
            | ["checkouts", _, "orchestration", "inspect" | "audit"]
            // HS2-CRBR8X: this machine's journal of the sessions it hosted.
            | ["checkouts", _, "orchestration", "hosted-audit"]
            | ["checkouts", _, "orchestration", "policy"]
            // HS2-W27N1D: the project type and the projects an orchestration project adds.
            | ["checkouts", _, "orchestration", "project-type" | "projects"]
            | ["checkouts", _, "orchestration", "projects", _]
            // HS2-92FJXM: this server's open checkouts, which another machine may add.
            | ["checkouts", _, "orchestration", "hosted-projects"]
            // HS2-0G80WD: and remove one from there.
            | ["checkouts", _, "orchestration", "hosted-projects", _]
            | [
                "checkouts",
                _,
                "orchestration",
                "policy",
                // HS2-TZJYKH: Start/Pause and one target's role sessions, edited in the runtime.
                "validate" | "dry-run" | "automatic" | "role-sessions"
            ]
            // HS2-XHQ1EH: permission requests and remembered rules.
            | ["checkouts", _, "orchestration", "permissions"]
            | ["checkouts", _, "orchestration", "permissions", _]
            | ["checkouts", _, "orchestration", "permission-rules"]
            | ["checkouts", _, "orchestration", "permission-rules", _]
            // HS2-JWV5S1: the retired grant and approval files.
            | ["checkouts", _, "orchestration", "retired-permissions"]
            // HS2-AZ15GA: orchestrating-side ticket operations and the hosted half.
            | ["checkouts", _, "orchestration", "tickets", _]
            | ["checkouts", _, "target-tickets"]
            // HS2-D85G19: one bounded page of a hosted source's open tickets.
            | ["checkouts", _, "target-tickets", "list"]
            // HS2-B6236S: one hosted ticket's cost reading.
            | ["checkouts", _, "target-tickets", "cost"]
            // HS2-EBHDSB: runs (orchestrating) and the hosted exact claim.
            | ["checkouts", _, "orchestration", "runs"]
            | ["checkouts", _, "orchestration", "runs", _]
            | ["checkouts", _, "orchestration", "runs", _, _]
            | ["checkouts", _, "orchestration", "run-events"]
            // HS2-5JBYPV: gates of runs. Linking, syncing and deployment requests are
            // `runs/{run}/{gates,gate-sync,deployments,reviews}` above.
            | ["checkouts", _, "orchestration", "gates"]
            | ["checkouts", _, "orchestration", "gates", _]
            // HS2-WBREDM: reconcile every unfinished run of the owner.
            | ["checkouts", _, "orchestration", "run-reconcile"]
            // HS2-S13719: the progress and cost summary of the owner's runs.
            | ["checkouts", _, "orchestration", "summary"]
            // HS2-J89JC7: the plan as dependency waves, a long poll by version.
            | ["checkouts", _, "orchestration", "timeline"]
            // HS2-S3FKJ7: the orchestration lines of a target checkout's tickets.
            | ["checkouts", _, "orchestration", "target-lines"]
            // HS2-3D8D6V: the same lines for a checkout on a remote server bound here.
            | ["remotes", _, "checkouts", _, "orchestration", "target-lines"]
            // HS2-KB2Y51: one push pass (orchestrating) and the hosted observations.
            | ["checkouts", _, "orchestration", "target-lines", "push"]
            | ["checkouts", _, "target-line-observations"]
            // HS2-K8AJBK: the hosted gate verdicts another machine pushes.
            | ["checkouts", _, "target-gate-verdicts"]
            | ["checkouts", _, "target-claims"]
            | ["checkouts", _, "target-events"]
            // HS2-2CR7H3: one milestone of a hosted checkout with its members.
            | ["checkouts", _, "target-milestones"]
            // HS2-AHG7HW: tool capacity states, signals and selection.
            | ["checkouts", _, "orchestration", "tool-capacity"]
            | [
                "checkouts",
                _,
                "orchestration",
                "tool-capacity",
                "signals" | "select"
            ]
            // HS2-J8PRTV: the hosted capacity snapshot and admission answer.
            | ["checkouts", _, "target-capacity" | "target-admission"]
            // HS2-FJ6MDW: the hosted project's speculation setting alone.
            | ["checkouts", _, "target-speculation"]
            // HS2-G1PKK2: a long poll on the hosting machine's resource wait.
            | ["checkouts", _, "target-resource-wait"]
            // HS2-WN0MXZ: validation steps (orchestrating) and the hosted execution.
            | ["checkouts", _, "orchestration", "validations", _]
            | ["checkouts", _, "target-validations"]
            | ["checkouts", _, "target-validation-profiles"]
            // HS2-WDQZ37: a target's CI gate watched on the machine that hosts it.
            | ["checkouts", _, "target-gates"]
            // HS2-G3VAK4: a deployment run on the machine that hosts the target.
            | ["checkouts", _, "target-deployments"]
            // HS2-ZCR3Y7: kept step output, machine-local.
            | ["checkouts", _, "target-validation-output", _]
            // HS2-42TARA: the plan of prerequisites and its readiness.
            | ["checkouts", _, "orchestration", "readiness", _]
            // HS2-GDJXGZ: orchestrator-owned sessions (orchestrating) and the hosted half.
            | ["checkouts", _, "orchestration", "sessions"]
            | ["checkouts", _, "orchestration", "sessions", _]
            | ["checkouts", _, "orchestration", "sessions", _, _]
            | ["checkouts", _, "orchestration", "session-sync"]
            | ["checkouts", _, "target-sessions"]
            // HS2-5P112Z: a project's home pool, joined by workers on its other sites.
            | ["checkouts", _, "target-pool"]
            // HS2-ECWG50: the scheduler's plan, explanation, decision log and tick.
            | ["checkouts", _, "orchestration", "scheduler", _]
            // HS2-HCW7MD: Propose Plan and where planning stands.
            | ["checkouts", _, "orchestration", "planning", _]
            // HS2-A4RVYA: plan templates and their applies.
            | ["checkouts", _, "orchestration", "templates", _]
            // HS2-KXKA7X: this machine's triggers, and a hosted branch head.
            | ["checkouts", _, "orchestration", "triggers", _]
            | ["checkouts", _, "target-branch-head"]
            | ["remote-checkouts", _, "resolution"]
    )
}

/// Used by the serving-machine ACL and the actual HTTP-backend origin guard.
/// Lists/declarations/hosted metadata are ordinary authenticated project data.
pub fn is_machine_path(path: &str) -> bool {
    matches!(
        parts(path).as_slice(),
        [
            "checkouts",
            _,
            "orchestration",
            "targets",
            _,
            // HS2-J8PRTV: capacity and admission pass this machine's gate and
            // policy. The hosted `target-capacity` and `target-admission` routes stay
            // ordinary authenticated data so a remote orchestrator can reach them.
            "binding" | "resolve" | "access" | "capacity" | "admission"
        ] | ["checkouts", _, "orchestration", "inspect" | "audit"]
            // HS2-SHH7WW: the sites view reads this machine's bindings.
            | ["checkouts", _, "orchestration", "sites"]
            // HS2-CRBR8X: only this machine's owner reads what it hosted.
            | ["checkouts", _, "orchestration", "hosted-audit"]
            // HS2-W27N1D: adding binds on this machine and removing unbinds here. The
            // project type is a checked-in setting and stays ordinary project data.
            | ["checkouts", _, "orchestration", "projects"]
            | ["checkouts", _, "orchestration", "projects", _]
            // HS2-YCJDEB: a dry run reads this machine's bindings and remembered rules.
            | ["checkouts", _, "orchestration", "policy", "dry-run"]
            // HS2-XHQ1EH: permission requests and remembered rules are this machine's.
            | ["checkouts", _, "orchestration", "permissions"]
            | ["checkouts", _, "orchestration", "permissions", _]
            | ["checkouts", _, "orchestration", "permission-rules"]
            | ["checkouts", _, "orchestration", "permission-rules", _]
            // HS2-JWV5S1: so are the retired files.
            | ["checkouts", _, "orchestration", "retired-permissions"]
            // HS2-AZ15GA: orchestrating uses this machine's gate and bindings. The
            // hosted `target-tickets` routes stay ordinary authenticated project data,
            // because a remote orchestrator must reach them.
            | ["checkouts", _, "orchestration", "tickets", _]
            // HS2-EBHDSB: run records are this machine's.
            | ["checkouts", _, "orchestration", "runs"]
            | ["checkouts", _, "orchestration", "runs", _]
            | ["checkouts", _, "orchestration", "runs", _, _]
            | ["checkouts", _, "orchestration", "run-events"]
            // HS2-5JBYPV: gate records are this machine's.
            | ["checkouts", _, "orchestration", "gates"]
            | ["checkouts", _, "orchestration", "gates", _]
            // HS2-WBREDM
            | ["checkouts", _, "orchestration", "run-reconcile"]
            // HS2-S13719: computed from this machine's records.
            | ["checkouts", _, "orchestration", "summary"]
            // HS2-J89JC7: computed from this machine's records.
            | ["checkouts", _, "orchestration", "timeline"]
            // HS2-S3FKJ7: computed from this machine's bindings and timelines.
            | ["checkouts", _, "orchestration", "target-lines"]
            // HS2-3D8D6V: and so are the lines of a remote checkout bound here.
            | ["remotes", _, "checkouts", _, "orchestration", "target-lines"]
            // HS2-KB2Y51: a push pass uses this machine's bindings and credentials.
            // The hosted `target-line-observations` route stays ordinary
            // authenticated data so the owner's machine can reach it.
            | ["checkouts", _, "orchestration", "target-lines", "push"]
            // HS2-AHG7HW: observed tool capacity is this machine's.
            | ["checkouts", _, "orchestration", "tool-capacity"]
            | [
                "checkouts",
                _,
                "orchestration",
                "tool-capacity",
                "signals" | "select"
            ]
            // HS2-WN0MXZ: step definitions and results are this machine's, and a run
            // passes its gate. The hosted `target-validations` route stays ordinary
            // authenticated data so a remote orchestrator can reach it.
            | ["checkouts", _, "orchestration", "validations", _]
            // HS2-ZCR3Y7: kept step output never leaves the machine that ran the step.
            | ["checkouts", _, "target-validation-output", _]
            // HS2-42TARA: the plan and what it is computed from are this machine's.
            | ["checkouts", _, "orchestration", "readiness", _]
            // HS2-GDJXGZ: session records are this machine's and a start passes its
            // gate. The hosted `target-sessions` route stays ordinary authenticated
            // data so a remote orchestrator can reach it.
            | ["checkouts", _, "orchestration", "sessions"]
            | ["checkouts", _, "orchestration", "sessions", _]
            | ["checkouts", _, "orchestration", "sessions", _, _]
            | ["checkouts", _, "orchestration", "session-sync"]
            // HS2-ECWG50: scheduling reads and writes this machine's records.
            | ["checkouts", _, "orchestration", "scheduler", _]
            // HS2-HCW7MD: the planner runs on this machine, in the project itself.
            | ["checkouts", _, "orchestration", "planning", _]
            // HS2-A4RVYA: an apply starts the planner on this machine and reads its
            // permission ledger; templates are read and written beside its plan.
            | ["checkouts", _, "orchestration", "templates", _]
            // HS2-KXKA7X: triggers live on one machine, like command schedules. The
            // hosted `target-branch-head` route stays ordinary authenticated data so a
            // remote orchestrator can reach it.
            | ["checkouts", _, "orchestration", "triggers", _]
    )
}

/// The only project-wrapper requests that bypass reopen/relink/startup recovery.
pub fn is_cleanup_request(method: &str, path: &str) -> bool {
    matches!(method, "GET" | "DELETE")
        && matches!(
            parts(path).as_slice(),
            ["checkouts", _, "orchestration", "targets", _, "binding"]
        )
}

/// Split a routing path into segments without inspecting its optional query.
pub fn parts(path: &str) -> Vec<&str> {
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    path.trim_start_matches('/').split('/').collect()
}
