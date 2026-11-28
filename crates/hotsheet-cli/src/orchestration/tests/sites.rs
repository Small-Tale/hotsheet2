//! HS2-SHH7WW: sites of one project through the shared runtime: the HTTP-shaped
//! routes the CLI, server and MCP share, and one active run per ticket of a project
//! against a real git ticket store.
use hotsheet_model::Ticket;
use hotsheet_ticketing::orchestration::{
    PolicyStore, RunError, RunState, SetPolicy, SiteError, TargetAction,
};
use hotsheet_ticketing::{NewTicket, ops};
use serde_json::{Value, json};

use super::tickets::{Machine, NOW, bind_and_allow, machine, unsupported, worker};
use super::*;

fn target_ticket(m: &Machine, title: &str) -> Ticket {
    ops::create(
        &m.target_store,
        ulid::Ulid::new(),
        "TGT",
        NOW.into(),
        NewTicket {
            title: title.into(),
            ..Default::default()
        },
    )
    .unwrap()
}

fn group(m: &Machine, site: u128, project: Option<u128>, tx: &mut Transaction<'_>) -> Value {
    let revision = m.runtime.declarations(&m.owner.id).unwrap().revision;
    let body = match project {
        Some(project) => {
            json!({"expected_revision":revision,"label":"Target","site_of":id(project)})
        }
        None => json!({"expected_revision":revision,"label":"Target","clear_site_of":true}),
    };
    m.runtime
        .request(
            "PATCH",
            &format!(
                "/checkouts/{}/orchestration/targets/{}",
                m.owner.id,
                id(site)
            ),
            &body,
            tx,
        )
        .unwrap()
}

#[test]
fn hs2_shh7ww_sites_routes_add_group_list_and_refuse_with_codes() {
    let m = machine(10, false, unsupported);
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let prefix = format!("/checkouts/{}/orchestration/targets", m.owner.id);
    let sites_path = format!("/checkouts/{}/orchestration/sites", m.owner.id);
    assert!(is_path(&sites_path) && is_machine_path(&sites_path));
    let empty = m
        .runtime
        .request("GET", &sites_path, &Value::Null, &mut tx)
        .unwrap();
    assert_eq!(empty, json!({"revision":null,"projects":[]}));
    let first = m
        .runtime
        .request(
            "POST",
            &prefix,
            &json!({"expected_revision":null,"target_id":id(1),"label":"Widgets"}),
            &mut tx,
        )
        .unwrap();
    // A site of a project that is not declared: 404 with its own code, nothing written.
    let unknown = m
        .runtime
        .request(
            "POST",
            &prefix,
            &json!({"expected_revision":first["revision"],"target_id":id(2),"label":"Remote","site_of":id(9)}),
            &mut tx,
        )
        .unwrap_err();
    assert_eq!(unknown.code(), "site_project_unknown");
    assert_eq!(error_status(&unknown), 404);
    let added = m
        .runtime
        .request(
            "POST",
            &prefix,
            &json!({"expected_revision":first["revision"],"target_id":id(2),"label":"Widgets remote","site_of":id(1)}),
            &mut tx,
        )
        .unwrap();
    assert_eq!(added["targets"][1]["site_of"], id(1));
    // A chain is a conflict.
    let chain = m
        .runtime
        .request(
            "POST",
            &prefix,
            &json!({"expected_revision":added["revision"],"target_id":id(3),"label":"Chain","site_of":id(2)}),
            &mut tx,
        )
        .unwrap_err();
    assert!(matches!(chain, OrchestrationError::Site(SiteError::Chain)));
    assert_eq!(error_status(&chain), 409);
    // Setting and clearing at once is a bad request.
    assert!(matches!(
        m.runtime.request(
            "PATCH",
            &format!("{prefix}/{}", id(2)),
            &json!({"expected_revision":added["revision"],"label":"Widgets remote","site_of":id(1),"clear_site_of":true}),
            &mut tx,
        ),
        Err(OrchestrationError::Invalid(_))
    ));
    let sites = m
        .runtime
        .request("GET", &sites_path, &Value::Null, &mut tx)
        .unwrap();
    assert_eq!(sites["revision"], added["revision"]);
    assert_eq!(sites["projects"].as_array().unwrap().len(), 1);
    let project = &sites["projects"][0];
    assert_eq!(project["project_id"], id(1));
    assert_eq!(project["sites"][0]["target_id"], id(1));
    assert_eq!(project["sites"][0]["project"], true);
    assert_eq!(project["sites"][1]["target_id"], id(2));
    assert_eq!(project["sites"][1]["project"], false);
    assert_eq!(project["sites"][1]["destination"], Value::Null);
    // Removing the project while its site is active is refused.
    let removing = m
        .runtime
        .request(
            "DELETE",
            &format!("{prefix}/{}", id(1)),
            &json!({"expected_revision":added["revision"]}),
            &mut tx,
        )
        .unwrap_err();
    assert_eq!(removing.code(), "site_project_has_sites");
    // A request field an older host does not know is refused there; this host knows it.
    assert!(
        m.runtime
            .request(
                "POST",
                &prefix,
                &json!({"expected_revision":added["revision"],"label":"X","site_of":id(1),"site_priority":1}),
                &mut tx,
            )
            .is_err()
    );
}

fn dispatch_through(
    m: &Machine,
    orchestration: &Ticket,
    site: u128,
    target: &Ticket,
    operation: &str,
    worker_id: &str,
    tx: &mut Transaction<'_>,
) -> Result<RunView, OrchestrationError> {
    m.runtime.run_dispatch(
        &m.owner.id,
        serde_json::from_value(json!({
            "ticket": {"connection_id": m.owner_connection(), "native_id": orchestration.id.to_string()},
            "target_id": id(site), "connection_id": m.target_connection(),
            "native_id": target.id.to_string(), "operation_id": operation,
            "worker_id": worker_id, "worker_label": worker_id,
        }))
        .unwrap(),
        Some(&worker()),
        tx,
    )
}

/// Two targets bound to the same checkout: grouped, one ticket has one active run
/// whichever site dispatches it, and nothing is asked of the target the second time.
#[test]
fn hs2_shh7ww_a_ticket_dispatched_through_two_sites_has_one_active_run() {
    let m = machine(10, false, unsupported);
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let actions = [TargetAction::TicketsRead, TargetAction::WorkStart];
    bind_and_allow(&m, 1, &actions, &mut tx);
    bind_and_allow(&m, 2, &actions, &mut tx);
    group(&m, 2, Some(1), &mut tx);
    let sites = m.runtime.sites(&m.owner.id).unwrap();
    assert_eq!(sites.projects.len(), 1);
    assert_eq!(sites.projects[0].sites.len(), 2);
    assert!(
        sites.projects[0]
            .sites
            .iter()
            .all(|site| site.destination.is_some())
    );

    let orchestration = m.orchestration_ticket("Coordinate");
    let first = target_ticket(&m, "First target ticket");
    let run = dispatch_through(&m, &orchestration, 1, &first, "op-1", "worker-a", &mut tx)
        .unwrap()
        .run;
    assert_eq!(run.state, RunState::Dispatched);
    let second = dispatch_through(&m, &orchestration, 2, &first, "op-2", "worker-b", &mut tx);
    assert!(matches!(
        second,
        Err(OrchestrationError::Run(RunError::TargetActive))
    ));
    assert_eq!(m.runtime.runs().list(&m.owner.id, false).unwrap().len(), 1);
    // The target's claim is untouched by the refused second dispatch.
    let held = m.target_store.read_ticket(&first.id).unwrap();
    assert_eq!(held.claimed_by.as_deref(), Some("worker-a"));
    assert_eq!(held.claim_count, 1);

    // Separating the sites while a run stands on a ticket is fine: one run per site.
    group(&m, 2, None, &mut tx);
    // Grouping again while only one run stands is fine too; a second run through the
    // other site after separation would make the grouping refused (HS2-SHH7WW).
    group(&m, 2, Some(1), &mut tx);
}

/// HS2-D4G81Q: the sites view reads what each bound site's machine is only when asked,
/// through the gated capacity read with its actor in the query or a body; a site this
/// machine does not bind is not read, and a refused read names its code.
#[test]
fn hs2_d4g81q_sites_view_reads_each_bound_sites_machine_when_asked() {
    use hotsheet_ticketing::orchestration::{HostCapabilities, OsFamily};
    use std::sync::atomic::Ordering;
    let mut m = machine(10, false, unsupported);
    let probe = super::capacity::probed(&mut m);
    probe.set(|observation| {
        observation.capabilities = Some(HostCapabilities::bare(OsFamily::Macos, "arm64"));
    });
    let mut rng = Rng(100);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    bind_and_allow(&m, 1, &[TargetAction::GatesObserve], &mut tx);
    // A second site of the project, declared but not bound on this machine.
    let revision = m.runtime.declarations(&m.owner.id).unwrap().revision;
    m.runtime
        .request(
            "POST",
            &format!("/checkouts/{}/orchestration/targets", m.owner.id),
            &json!({"expected_revision":revision,"target_id":id(2),"label":"Widgets laptop","site_of":id(1)}),
            &mut tx,
        )
        .unwrap();
    let path = format!("/checkouts/{}/orchestration/sites", m.owner.id);

    // Unasked, the view contacts nothing and carries no machine.
    let plain = m
        .runtime
        .request("GET", &path, &Value::Null, &mut tx)
        .unwrap();
    assert_eq!(probe.asked.load(Ordering::SeqCst), 0);
    for site in plain["projects"][0]["sites"].as_array().unwrap() {
        assert!(site.get("capabilities").is_none() && site.get("capabilities_error").is_none());
    }

    // Asked with the actor in the query: the bound site's machine, and nothing for the other.
    let read = m
        .runtime
        .request(
            "GET",
            &format!("{path}?capabilities=true&actor_id=worker-1&actor_role=ai"),
            &Value::Null,
            &mut tx,
        )
        .unwrap();
    assert_eq!(probe.asked.load(Ordering::SeqCst), 1);
    let sites = &read["projects"][0]["sites"];
    assert_eq!(sites[0]["target_id"], id(1));
    assert_eq!(sites[0]["capabilities"]["os"], "macos");
    assert_eq!(sites[0]["capabilities"]["arch"], "arm64");
    assert!(sites[0].get("capabilities_error").is_none());
    assert_eq!(sites[1]["target_id"], id(2));
    assert!(sites[1].get("capabilities").is_none() && sites[1].get("capabilities_error").is_none());
    // The same read with the actor in a body, as the CLI and MCP send it.
    let posted = m
        .runtime
        .request(
            "POST",
            &path,
            &json!({"capabilities":true,"actor":{"role":"ai","id":"worker-1"}}),
            &mut tx,
        )
        .unwrap();
    assert_eq!(posted, read);
    assert_eq!(
        m.runtime
            .request("POST", &path, &json!({"capabilities":false}), &mut tx)
            .unwrap(),
        plain
    );
    // A machine that reports nothing about itself reads as no capabilities, not an error.
    probe.set(|observation| observation.capabilities = None);
    let bare = m
        .runtime
        .request(
            "GET",
            &format!("{path}?capabilities=true&actor_id=worker-1&actor_role=ai"),
            &Value::Null,
            &mut tx,
        )
        .unwrap();
    assert!(
        bare["projects"][0]["sites"][0]
            .get("capabilities")
            .is_none()
    );
    assert!(
        bare["projects"][0]["sites"][0]
            .get("capabilities_error")
            .is_none()
    );

    // A read the gate refuses names its code and hides nothing else.
    let refused = m
        .runtime
        .request(
            "GET",
            &format!("{path}?capabilities=true"),
            &Value::Null,
            &mut tx,
        )
        .unwrap();
    let site = &refused["projects"][0]["sites"][0];
    assert!(site.get("capabilities").is_none());
    assert!(
        site["capabilities_error"]
            .as_str()
            .is_some_and(|code| !code.is_empty())
    );
    assert_eq!(refused["projects"][0]["sites"][1]["target_id"], id(2));
    // Malformed requests are refused as a whole.
    for (method, wrong, body) in [
        ("GET", format!("{path}?capabilities=yes"), Value::Null),
        ("POST", path.clone(), json!({"capabilities":true,"extra":1})),
    ] {
        assert!(matches!(
            m.runtime.request(method, &wrong, &body, &mut tx),
            Err(OrchestrationError::Invalid(_) | OrchestrationError::UnknownField { .. })
        ));
    }
}

/// HS2-NAA3HV: `POST …/targets/{target}/make-home` through the shared runtime the CLI,
/// server and MCP use: one manifest revision, the policy's per-target entries moved with
/// the home, a person's act when the policy changes, and a stale revision refused.
#[test]
fn hs2_naa3hv_make_home_route_moves_the_home_and_its_policy_entries() {
    let m = machine(10, false, unsupported);
    let mut rng = Rng(300);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let prefix = format!("/checkouts/{}/orchestration/targets", m.owner.id);
    let make_home = format!("{prefix}/{}/make-home", id(2));
    assert!(is_path(&make_home));
    assert!(
        !is_machine_path(&make_home),
        "like a rename, any device role may ask"
    );
    let first = m
        .runtime
        .request(
            "POST",
            &prefix,
            &json!({"expected_revision":null,"target_id":id(1),"label":"Widgets"}),
            &mut tx,
        )
        .unwrap();
    let added = m
        .runtime
        .request(
            "POST",
            &prefix,
            &json!({"expected_revision":first["revision"],"target_id":id(2),"label":"Widgets laptop","site_of":id(1)}),
            &mut tx,
        )
        .unwrap();
    let person = json!({"role":"human","id":"maintainer"});
    let policy_path = format!("/checkouts/{}/orchestration/policy", m.owner.id);
    m.runtime
        .request(
            "PUT",
            &policy_path,
            &json!({"expected_revision":null,"actor":person,"policy":{
                "targets":[{"target_id":id(1),"max_sessions":1}],
                "placement":{"role_sessions":[{"target_id":id(1),"roles":["dispatcher"]}]}
            }}),
            &mut tx,
        )
        .unwrap();
    // The policy names the old home, so moving it is a person's act.
    let ai = m
        .runtime
        .request(
            "POST",
            &make_home,
            &json!({"expected_revision":added["revision"],"actor":{"role":"ai","id":"claude-1"}}),
            &mut tx,
        )
        .unwrap_err();
    assert_eq!(
        m.runtime.declarations(&m.owner.id).unwrap().revision,
        added["revision"].as_str().map(str::to_owned),
        "a refused re-home writes nothing: {ai:?}"
    );
    // A stale revision is a conflict.
    assert!(matches!(
        m.runtime.request(
            "POST",
            &make_home,
            &json!({"expected_revision":first["revision"],"actor":person}),
            &mut tx,
        ),
        Err(OrchestrationError::Conflict)
    ));
    let made = m
        .runtime
        .request(
            "POST",
            &make_home,
            &json!({"expected_revision":added["revision"],"actor":person}),
            &mut tx,
        )
        .unwrap();
    assert_eq!(made["previous_home"], id(1));
    assert_ne!(made["revision"], added["revision"]);
    assert_eq!(made["targets"][0]["site_of"], id(2));
    assert_eq!(made["targets"][1]["site_of"], Value::Null);
    let policy = m
        .runtime
        .request("GET", &policy_path, &Value::Null, &mut tx)
        .unwrap();
    assert_eq!(made["policy_revision"], policy["revision"]);
    assert_eq!(policy["policy"]["targets"][0]["target_id"], id(2));
    assert_eq!(
        policy["policy"]["placement"]["role_sessions"][0]["target_id"],
        id(2)
    );
    // The new home is a home now: asking again is refused, and nothing changes.
    assert!(matches!(
        m.runtime.request(
            "POST",
            &make_home,
            &json!({"expected_revision":made["revision"],"actor":person}),
            &mut tx,
        ),
        Err(OrchestrationError::Invalid(_))
    ));
    // Back again, without any policy entry for either site, an AI actor may do it too.
    m.runtime
        .request(
            "PUT",
            &policy_path,
            &json!({"expected_revision":policy["revision"],"actor":person,"policy":{}}),
            &mut tx,
        )
        .unwrap();
    let back = m
        .runtime
        .request(
            "POST",
            &format!("{prefix}/{}/make-home", id(1)),
            &json!({"expected_revision":made["revision"],"actor":{"role":"ai","id":"claude-1"}}),
            &mut tx,
        )
        .unwrap();
    assert_eq!(back["previous_home"], id(2));
    assert_eq!(back["targets"][1]["site_of"], id(1));
    assert_eq!(back["targets"][0]["site_of"], Value::Null);
}

#[test]
fn hs2_skeaa4_make_home_restores_grouping_after_policy_conflict() {
    struct InterleavedRng<F> {
        update_policy: Option<F>,
        rng: Rng,
    }

    impl<F: FnOnce()> hotsheet_ticketing::Rng for InterleavedRng<F> {
        fn next_u128(&mut self) -> u128 {
            if let Some(update_policy) = self.update_policy.take() {
                update_policy();
            }
            hotsheet_ticketing::Rng::next_u128(&mut self.rng)
        }
    }

    let m = machine(10, false, unsupported);
    let mut rng = Rng(300);
    let mut tx = Transaction {
        clock: &Clock,
        rng: &mut rng,
    };
    let targets = format!("/checkouts/{}/orchestration/targets", m.owner.id);
    let mut revision = Value::Null;
    for (target, label, site_of) in [
        (1, "Widgets", None),
        (2, "Widgets laptop", Some(id(1))),
        (3, "Widgets desktop", Some(id(1))),
    ] {
        let view = m
            .runtime
            .request(
                "POST",
                &targets,
                &json!({
                    "expected_revision":revision,"target_id":id(target),"label":label,"site_of":site_of,
                }),
                &mut tx,
            )
            .unwrap();
        revision = view["revision"].clone();
    }
    let original = m.runtime.declarations(&m.owner.id).unwrap();
    let person = json!({"role":"human","id":"maintainer"});
    m.runtime
        .request(
            "PUT",
            &format!("/checkouts/{}/orchestration/policy", m.owner.id),
            &json!({"expected_revision":null,"actor":person,"policy":{
                "targets":[{"target_id":id(1),"max_sessions":1}]
            }}),
            &mut tx,
        )
        .unwrap();
    let policy = m.runtime.policy(&m.owner.id).unwrap();
    let mut edited = policy.policy.unwrap();
    edited.targets[0].max_sessions = Some(2);
    let concurrent_policy = SetPolicy {
        expected_revision: policy.revision,
        policy: edited.clone(),
    };
    let mut saved = None;
    let mut interleaved = InterleavedRng {
        // Persist an independent policy change as make-home mints the new manifest
        // revision, after it has read the old policy and before its policy write.
        update_policy: Some(|| {
            saved = Some(
                PolicyStore::new(Path::new(&m.owner.root))
                    .set(
                        concurrent_policy,
                        None,
                        &mut Transaction {
                            clock: &Clock,
                            rng: &mut Rng(500),
                        },
                    )
                    .unwrap(),
            );
        }),
        rng: Rng(400),
    };
    let make_home = format!("{targets}/{}/make-home", id(2));
    let conflict = m
        .runtime
        .request(
            "POST",
            &make_home,
            &json!({"expected_revision":revision,"actor":person}),
            &mut Transaction {
                clock: &Clock,
                rng: &mut interleaved,
            },
        )
        .unwrap_err();
    assert!(matches!(conflict, OrchestrationError::Conflict));

    let restored = m.runtime.declarations(&m.owner.id).unwrap();
    assert_eq!(restored.targets, original.targets);
    assert_ne!(restored.revision, original.revision);
    assert_eq!(m.runtime.policy(&m.owner.id).unwrap(), saved.unwrap());

    let retried = m
        .runtime
        .request(
            "POST",
            &make_home,
            &json!({"expected_revision":restored.revision,"actor":person}),
            &mut tx,
        )
        .unwrap();
    assert_eq!(retried["previous_home"], id(1));
    edited.targets[0].target_id = id(2);
    assert_eq!(m.runtime.policy(&m.owner.id).unwrap().policy, Some(edited));
}
