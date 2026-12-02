use super::transport_paths::{is_cleanup_request, is_machine_path, is_path, parts};

#[test]
fn hs2_g131dp_transport_classifiers_preserve_hosted_routes_and_cleanup_scope() {
    let binding = "/checkouts/owner/orchestration/targets/target/binding";
    let matched_binding = "/checkouts/{owner}/orchestration/targets/{target}/binding?revision=2";
    for (path, orchestration, machine_local, cleanup) in [
        (binding, true, true, true),
        (matched_binding, true, true, true),
        (
            "/checkouts/owner/orchestration/targets/target/resolve",
            true,
            true,
            false,
        ),
        (
            "/checkouts/owner/orchestration/hosted-projects",
            true,
            false,
            false,
        ),
        (
            "/checkouts/owner/target-capacity?detail=true",
            true,
            false,
            false,
        ),
        ("/checkouts/owner/target-sessions", true, false, false),
        (
            "/checkouts/owner/target-validation-output/job",
            true,
            true,
            false,
        ),
        (
            "/remotes/peer/checkouts/owner/orchestration/target-lines",
            true,
            true,
            false,
        ),
        ("/remote-checkouts/target/resolution", true, false, false),
        ("/checkouts/owner/tickets", false, false, false),
    ] {
        assert_eq!(is_path(path), orchestration, "{path}");
        assert_eq!(is_machine_path(path), machine_local, "{path}");
        for method in ["GET", "DELETE"] {
            assert_eq!(is_cleanup_request(method, path), cleanup, "{method} {path}");
        }
        assert!(!is_cleanup_request("POST", path), "{path}");
    }

    assert_eq!(
        parts(matched_binding),
        [
            "checkouts",
            "{owner}",
            "orchestration",
            "targets",
            "{target}",
            "binding"
        ]
    );
}
