//! HS2-GQNA1G: the real headless command pairs through HTTP and private HTTPS.

use super::support::{cli, cli_binary, cli_failure, identity, isolated_command, owner_call, state};
use hotsheet_server::{app, tls};
use hotsheet_tls::{Paths, init_ca};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{net::TcpListener, process::Command, sync::oneshot, time::timeout};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hs2_gqna1g_the_cli_pairs_and_reuses_http_and_https_sessions() {
    for scheme in ["http", "https"] {
        let root = tempfile::tempdir().unwrap();
        let server_home = root.path().join("server");
        let cli_home = root.path().join("client");
        let server_id = identity(&server_home).server_id;
        let router = app(state(&root.path().join("store"), &server_home)
            .with_machine_remote_auth()
            .unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("{scheme}://{}", listener.local_addr().unwrap());
        let (stop, stopped) = oneshot::channel::<()>();
        let shutdown = async {
            let _ = stopped.await;
        };
        let served = router.clone();
        let paths = Paths::at(root.path().join("tls"));
        let mut arguments = vec!["pair", "--origin", &origin, "--label", "Synthetic CLI"];
        let ca_file = paths.ca_cert();
        let task = if scheme == "https" {
            init_ca(&paths, &[]).unwrap();
            let config = tls::build_https_server_config(&paths).unwrap();
            arguments.extend(["--ca-file", ca_file.to_str().unwrap()]);
            tokio::spawn(tls::serve_tls(listener, served, config, shutdown))
        } else {
            tokio::spawn(async move {
                axum::serve(listener, served)
                    .with_graceful_shutdown(shutdown)
                    .await?;
                Ok(())
            })
        };
        let (_, initial, _) = owner_call(&router, "GET", "/remote-auth/owner", None, true).await;
        let after = initial["revision"].as_u64().unwrap();
        let mut command = Command::from(isolated_command(&cli_binary(), &cli_home));
        command
            .arg("--test-fixture-credentials")
            .arg("remote")
            .args(&arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let child = command.spawn().unwrap();
        let (status, list, _) = timeout(
            Duration::from_secs(10),
            owner_call(
                &router,
                "GET",
                &format!("/remote-auth/owner/changes?after={after}"),
                None,
                true,
            ),
        )
        .await
        .unwrap();
        assert_eq!(status, 200);
        assert_eq!(list["pending"].as_array().unwrap().len(), 1);
        let pending = &list["pending"][0];
        let id = pending["id"].as_str().unwrap();
        assert_eq!(pending["origin"], origin);
        let (status, _, _) = owner_call(
            &router,
            "POST",
            "/remote-auth/owner/approve",
            Some(json!({"id":id,"role":"read_only"})),
            true,
        )
        .await;
        assert_eq!(status, 204);
        let output = timeout(Duration::from_secs(12), child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(stderr.contains(&format!(
            "hotsheet-cli remote sessions approve {id} --role read_only"
        )));
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(reply["remote"]["identity"]["server_id"], server_id);
        assert_eq!(reply["remote"]["origin"], origin);
        assert!(!reply["checkouts"].is_null());
        let binding = reply["remote"]["id"].as_str().unwrap();
        let session = cli(&cli_home, &["session", binding]);
        assert_eq!(session["device"]["role"], "read_only");
        assert_eq!(cli(&cli_home, &arguments)["remote"]["id"], binding);
        let (_, final_list, _) = owner_call(&router, "GET", "/remote-auth/owner", None, true).await;
        assert_eq!(final_list["devices"].as_array().unwrap().len(), 1);
        assert!(final_list["pending"].as_array().unwrap().is_empty());
        if scheme == "https" {
            let wrong = Paths::at(root.path().join("wrong-tls"));
            init_ca(&wrong, &[]).unwrap();
            let wrong_ca = wrong.ca_cert();
            let failure = cli_failure(
                &root.path().join("other-client"),
                &["remote"],
                &[
                    "pair",
                    "--origin",
                    &origin,
                    "--label",
                    "Wrong CA",
                    "--ca-file",
                    wrong_ca.to_str().unwrap(),
                ],
            );
            assert!(!failure.contains("remote sessions approve"));
        }
        let _ = stop.send(());
        timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}
