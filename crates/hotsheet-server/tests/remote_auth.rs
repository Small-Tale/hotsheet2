//! HS2-7DBJMS: real router coverage for the local-owner / remote-browser boundary.
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};
use tower::ServiceExt;

#[path = "support/change_feed.rs"]
mod change_feed;

const ORIGIN: &str = "http://localhost:4175";
const SECRET: &str = "synthetic-local-secret";

fn fixture() -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_remote_auth(dir.path().join("home/remote-auth.json"))
        .unwrap();
    (dir, state)
}

fn request(
    method: &str,
    path: &str,
    body: Option<Value>,
    cookie: Option<&str>,
    csrf: Option<&str>,
    owner: bool,
) -> Request<Body> {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, ORIGIN);
    if let Some(cookie) = cookie {
        req = req.header(header::COOKIE, cookie);
    }
    if let Some(csrf) = csrf {
        req = req.header("x-hotsheet-csrf", csrf);
    }
    if owner {
        req = req.header("x-hotsheet-secret", SECRET);
    }
    match body {
        Some(value) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(value.to_string()))
            .unwrap(),
        None => req.body(Body::empty()).unwrap(),
    }
}

async fn json_body(response: axum::response::Response) -> Value {
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

#[tokio::test]
async fn hs2_gqna1g_redeem_waits_for_the_valid_proofs_own_approval() {
    let (_dir, state) = fixture();
    let clock = hotsheet_server::remote_auth::ManualClock::new(1_000);
    let router = app(state.with_remote_auth_clock(clock.clock()));
    let start = || {
        router.clone().oneshot(request(
            "POST",
            "/remote-auth/pair",
            Some(json!({"label":"Synthetic CLI"})),
            None,
            None,
            false,
        ))
    };
    let redeem = |pair: &Value, wait_ms| {
        request(
            "POST",
            "/remote-auth/redeem",
            Some(json!({"id":pair["id"],"challenge":pair["challenge"],"wait_ms":wait_ms})),
            None,
            None,
            false,
        )
    };

    let first = json_body(start().await.unwrap()).await;
    let second = json_body(start().await.unwrap()).await;
    let mut wrong_origin = redeem(&first, 8_000);
    wrong_origin
        .headers_mut()
        .insert(header::ORIGIN, "http://localhost:4176".parse().unwrap());
    assert_eq!(
        router.clone().oneshot(wrong_origin).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        router
            .clone()
            .oneshot(redeem(&second, 1))
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
    let mut waiting = pin!(router.clone().oneshot(redeem(&first, 8_000)));
    poll_fn(|cx| {
        assert!(waiting.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    let approved = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/owner/approve",
            Some(json!({"id":first["id"],"role":"read_only"})),
            None,
            None,
            true,
        ))
        .await
        .unwrap();
    assert_eq!(approved.status(), StatusCode::NO_CONTENT);
    let issued = tokio::time::timeout(std::time::Duration::from_secs(2), waiting)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(issued.status(), StatusCode::OK);
    assert_eq!(
        issued.headers().get_all(header::SET_COOKIE).iter().count(),
        2
    );
    assert_eq!(json_body(issued).await["role"], "read_only");
    assert_eq!(
        router
            .clone()
            .oneshot(redeem(&first, 8_000))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let mut rejected = pin!(router.clone().oneshot(redeem(&second, 8_000)));
    poll_fn(|cx| {
        assert!(rejected.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(
        router
            .clone()
            .oneshot(request(
                "POST",
                "/remote-auth/owner/reject",
                Some(json!({"id":second["id"]})),
                None,
                None,
                true,
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), rejected)
            .await
            .unwrap()
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let expired = json_body(start().await.unwrap()).await;
    clock.set(1_000 + hotsheet_server::remote_auth::PAIR_TTL);
    assert_eq!(
        router
            .clone()
            .oneshot(redeem(&expired, 8_000))
            .await
            .unwrap()
            .status(),
        StatusCode::GONE
    );
}

#[tokio::test]
async fn hs2_7dbjms_pair_approve_redeem_role_replay_revoke() {
    let (_dir, state) = fixture();
    let router = app(state);
    let denied = router
        .clone()
        .oneshot(request("GET", "/checkouts", None, None, None, false))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

    let pair = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/pair",
            Some(json!({"label":"Synthetic tablet"})),
            None,
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(pair.status(), StatusCode::CREATED);
    let pair = json_body(pair).await;
    let id = pair["id"].as_str().unwrap();
    let challenge = pair["challenge"].as_str().unwrap();
    let redeem_body = json!({"id":id,"challenge":challenge});
    let early = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/redeem",
            Some(redeem_body.clone()),
            None,
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(early.status(), StatusCode::CONFLICT);
    let unauthorized_approve = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/owner/approve",
            Some(json!({"id":id,"role":"read_only"})),
            None,
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(unauthorized_approve.status(), StatusCode::UNAUTHORIZED);
    let approved = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/owner/approve",
            Some(json!({"id":id,"role":"read_only"})),
            None,
            None,
            true,
        ))
        .await
        .unwrap();
    assert_eq!(approved.status(), StatusCode::NO_CONTENT);
    let redeemed = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/redeem",
            Some(redeem_body.clone()),
            None,
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(redeemed.status(), StatusCode::OK);
    let cookies = redeemed
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert!(cookies[0].contains("HttpOnly; SameSite=Strict"));
    assert!(!cookies[0].contains("Domain="));
    assert!(!cookies[0].contains("Secure"));
    let session = cookies[0].split(';').next().unwrap();
    let csrf = cookies[1]
        .split('=')
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let device = json_body(redeemed).await;
    assert_eq!(device["role"], "read_only");

    let replay = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/redeem",
            Some(redeem_body),
            None,
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);
    let read = router
        .clone()
        .oneshot(request(
            "GET",
            "/checkouts",
            None,
            Some(session),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(read.status(), StatusCode::OK);
    let write = router
        .clone()
        .oneshot(request(
            "POST",
            "/stores",
            Some(json!({})),
            Some(session),
            Some(csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(write.status(), StatusCode::FORBIDDEN);
    let owner_from_session = router
        .clone()
        .oneshot(request(
            "GET",
            "/remote-auth/owner",
            None,
            Some(session),
            None,
            false,
        ))
        .await
        .unwrap();
    // An ordinary session is authenticated but lacks the admin grant (HS2-DXM0YN).
    assert_eq!(owner_from_session.status(), StatusCode::FORBIDDEN);
    let revoked = router
        .clone()
        .oneshot(request(
            "DELETE",
            &format!(
                "/remote-auth/owner/devices/{}",
                device["id"].as_str().unwrap()
            ),
            None,
            None,
            None,
            true,
        ))
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::NO_CONTENT);
    let after = router
        .oneshot(request(
            "GET",
            "/checkouts",
            None,
            Some(session),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn hs2_7dbjms_origin_csrf_rotation_logout_and_restart() {
    let (dir, state) = fixture();
    let router = app(state);
    let pair = json_body(
        router
            .clone()
            .oneshot(request(
                "POST",
                "/remote-auth/pair",
                Some(json!({"label":"Synthetic laptop"})),
                None,
                None,
                false,
            ))
            .await
            .unwrap(),
    )
    .await;
    let id = pair["id"].as_str().unwrap();
    let challenge = pair["challenge"].as_str().unwrap();
    assert_eq!(
        router
            .clone()
            .oneshot(request(
                "POST",
                "/remote-auth/owner/approve",
                Some(json!({"id":id,"role":"read_write"})),
                None,
                None,
                true
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    let redeemed = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/redeem",
            Some(json!({"id":id,"challenge":challenge})),
            None,
            None,
            false,
        ))
        .await
        .unwrap();
    let cookies = redeemed
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let session = cookies[0].split(';').next().unwrap().to_owned();
    let csrf = cookies[1]
        .split('=')
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    let mut foreign = request("GET", "/checkouts", None, Some(&session), None, false);
    foreign
        .headers_mut()
        .insert(header::ORIGIN, "http://foreign.invalid".parse().unwrap());
    assert_eq!(
        router.clone().oneshot(foreign).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        router
            .clone()
            .oneshot(request(
                "POST",
                "/stores",
                Some(json!({})),
                Some(&session),
                None,
                false
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        router
            .clone()
            .oneshot(request(
                "POST",
                "/stores",
                Some(json!({})),
                Some(&session),
                Some("wrong"),
                false
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    // A write the session may make; `/stores` names a host path and needs host access since
    // HS2-S8R3PD, so it no longer proves CSRF acceptance for a plain session.
    let allowed = router
        .clone()
        .oneshot(request(
            "POST",
            "/checkouts/missing-checkout/close",
            Some(json!({})),
            Some(&session),
            Some(&csrf),
            false,
        ))
        .await
        .unwrap();
    assert_ne!(allowed.status(), StatusCode::UNAUTHORIZED);
    assert_ne!(allowed.status(), StatusCode::FORBIDDEN);

    let reopened = AppState::new(
        FsStore::open(dir.path().join("store")).unwrap(),
        SECRET.into(),
    )
    .unwrap()
    .with_machine_home(dir.path().join("home"))
    .with_remote_auth(dir.path().join("home/remote-auth.json"))
    .unwrap();
    let restarted = app(reopened);
    assert_eq!(
        restarted
            .clone()
            .oneshot(request(
                "GET",
                "/checkouts",
                None,
                Some(&session),
                None,
                false
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    let rotated = restarted
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/rotate",
            None,
            Some(&session),
            Some(&csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(rotated.status(), StatusCode::OK);
    let cookies = rotated
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let next_session = cookies[0].split(';').next().unwrap().to_owned();
    let next_csrf = cookies[1]
        .split('=')
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(
        restarted
            .clone()
            .oneshot(request(
                "GET",
                "/checkouts",
                None,
                Some(&session),
                None,
                false
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        restarted
            .clone()
            .oneshot(request(
                "GET",
                "/checkouts",
                None,
                Some(&next_session),
                None,
                false
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        restarted
            .clone()
            .oneshot(request(
                "POST",
                "/remote-auth/logout",
                None,
                Some(&next_session),
                Some(&next_csrf),
                false
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        restarted
            .oneshot(request(
                "GET",
                "/checkouts",
                None,
                Some(&next_session),
                None,
                false
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

/// Pair one browser end to end through the owner secret and return its session cookie,
/// CSRF token and device JSON.
async fn paired(router: &axum::Router, label: &str, approval: Value) -> (String, String, Value) {
    let id = pending(router, label).await;
    let mut body = approval;
    body["id"] = json!(id.0);
    let approved = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/owner/approve",
            Some(body),
            None,
            None,
            true,
        ))
        .await
        .unwrap();
    assert_eq!(approved.status(), StatusCode::NO_CONTENT);
    let redeemed = router
        .clone()
        .oneshot(request(
            "POST",
            "/remote-auth/redeem",
            Some(json!({"id": id.0, "challenge": id.1})),
            None,
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(redeemed.status(), StatusCode::OK);
    let cookies = redeemed
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| {
            value
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();
    let csrf = cookies[1].split_once('=').unwrap().1.to_owned();
    (cookies[0].clone(), csrf, json_body(redeemed).await)
}

/// Request pairing and return the pending id and challenge.
async fn pending(router: &axum::Router, label: &str) -> (String, String) {
    let pair = json_body(
        router
            .clone()
            .oneshot(request(
                "POST",
                "/remote-auth/pair",
                Some(json!({"label": label})),
                None,
                None,
                false,
            ))
            .await
            .unwrap(),
    )
    .await;
    (
        pair["id"].as_str().unwrap().to_owned(),
        pair["challenge"].as_str().unwrap().to_owned(),
    )
}

async fn status(router: &axum::Router, request: Request<Body>) -> StatusCode {
    router.clone().oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn hs2_85w6be_dxm0yn_admin_and_local_grants_gate_device_management() {
    let (_dir, state) = fixture();
    let router = app(state);
    let (plain, plain_csrf, plain_device) =
        paired(&router, "Synthetic phone", json!({"role": "read_write"})).await;
    assert_eq!(
        (plain_device["admin"].clone(), plain_device["local"].clone()),
        (json!(false), json!(false))
    );
    // A read-only admin still manages devices: admin is independent of the read role.
    let (admin, admin_csrf, admin_device) = paired(
        &router,
        "Synthetic tablet",
        json!({"role": "read_only", "admin": true}),
    )
    .await;
    let (host, host_csrf, host_device) = paired(
        &router,
        "Synthetic Mac",
        json!({"role": "read_write", "admin": true, "local": true}),
    )
    .await;
    assert_eq!(
        (host_device["admin"].clone(), host_device["local"].clone()),
        (json!(true), json!(true))
    );
    let me = json_body(
        router
            .clone()
            .oneshot(request(
                "GET",
                "/remote-auth/me",
                None,
                Some(&host),
                None,
                false,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        (me["admin"].clone(), me["local"].clone()),
        (json!(true), json!(true))
    );

    // An ordinary session can neither read nor change the device list.
    let target = pending(&router, "Synthetic laptop").await.0;
    let admin_path = format!(
        "/remote-auth/owner/devices/{}",
        admin_device["id"].as_str().unwrap()
    );
    for (method, path, body) in [
        ("GET", "/remote-auth/owner".to_owned(), None),
        ("GET", "/remote-auth/owner/changes?after=1".to_owned(), None),
        (
            "POST",
            "/remote-auth/owner/approve".to_owned(),
            Some(json!({"id": target, "role": "read_only"})),
        ),
        (
            "POST",
            "/remote-auth/owner/reject".to_owned(),
            Some(json!({"id": target})),
        ),
        ("PATCH", admin_path.clone(), Some(json!({"admin": false}))),
        ("DELETE", admin_path.clone(), None),
    ] {
        let code = status(
            &router,
            request(method, &path, body, Some(&plain), Some(&plain_csrf), false),
        )
        .await;
        assert_eq!(code, StatusCode::FORBIDDEN, "{method} {path}");
    }

    // An admin session lists devices and names itself as the manager.
    let listed = router
        .clone()
        .oneshot(request(
            "GET",
            "/remote-auth/owner",
            None,
            Some(&admin),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(listed.status(), StatusCode::OK);
    let listed = json_body(listed).await;
    assert_eq!(listed["manager"]["device_id"], admin_device["id"]);
    assert_eq!(listed["manager"]["local"], json!(false));
    assert_eq!(listed["pair_ttl_seconds"], json!(900));
    assert_eq!(listed["devices"].as_array().unwrap().len(), 3);
    assert_eq!(listed["pending"].as_array().unwrap().len(), 1);

    // Changes need the paired Origin and the CSRF token.
    let reject_target = json!({"id": target});
    assert_eq!(
        status(
            &router,
            request(
                "POST",
                "/remote-auth/owner/reject",
                Some(reject_target.clone()),
                Some(&admin),
                None,
                false,
            ),
        )
        .await,
        StatusCode::FORBIDDEN
    );
    let mut foreign = request(
        "POST",
        "/remote-auth/owner/reject",
        Some(reject_target),
        Some(&admin),
        Some(&admin_csrf),
        false,
    );
    foreign
        .headers_mut()
        .insert(header::ORIGIN, "https://attacker.invalid".parse().unwrap());
    assert_eq!(status(&router, foreign).await, StatusCode::UNAUTHORIZED);

    // HS2-KTHQE5: any admin, with or without host access itself, approves with and changes
    // both grants.
    let admin_change = |method: &str, path: &str, body: Value| {
        request(
            method,
            path,
            Some(body),
            Some(&admin),
            Some(&admin_csrf),
            false,
        )
    };
    assert_eq!(
        status(
            &router,
            admin_change(
                "POST",
                "/remote-auth/owner/approve",
                json!({"id": target, "role": "read_write", "admin": true, "local": true}),
            ),
        )
        .await,
        StatusCode::NO_CONTENT
    );
    let plain_path = format!(
        "/remote-auth/owner/devices/{}",
        plain_device["id"].as_str().unwrap()
    );
    for local in [true, false] {
        let changed = router
            .clone()
            .oneshot(admin_change("PATCH", &plain_path, json!({"local": local})))
            .await
            .unwrap();
        assert_eq!(changed.status(), StatusCode::OK);
        assert_eq!(json_body(changed).await["local"], json!(local));
    }
    // The admin may also grant host access to itself.
    let own = router
        .clone()
        .oneshot(admin_change("PATCH", &admin_path, json!({"local": true})))
        .await
        .unwrap();
    assert_eq!(own.status(), StatusCode::OK);
    assert_eq!(json_body(own).await["local"], json!(true));
    let promoted = router
        .clone()
        .oneshot(admin_change("PATCH", &plain_path, json!({"admin": true})))
        .await
        .unwrap();
    assert_eq!(promoted.status(), StatusCode::OK);
    assert_eq!(json_body(promoted).await["admin"], json!(true));
    assert_eq!(
        status(
            &router,
            admin_change("PATCH", &plain_path, json!({"owner": true}))
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        status(
            &router,
            admin_change(
                "PATCH",
                "/remote-auth/owner/devices/missing",
                json!({"admin": true})
            ),
        )
        .await,
        StatusCode::NOT_FOUND
    );
    // Revoking every session stays with the trusted host.
    assert_eq!(
        status(
            &router,
            request(
                "POST",
                "/remote-auth/owner/revoke-all",
                None,
                Some(&admin),
                Some(&admin_csrf),
                false,
            ),
        )
        .await,
        StatusCode::UNAUTHORIZED
    );

    // A host-trusted admin session may grant and remove host access.
    let granted = router
        .clone()
        .oneshot(request(
            "PATCH",
            &plain_path,
            Some(json!({"local": true, "role": "read_only"})),
            Some(&host),
            Some(&host_csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(granted.status(), StatusCode::OK);
    let granted = json_body(granted).await;
    assert_eq!(
        (granted["local"].clone(), granted["role"].clone()),
        (json!(true), json!("read_only"))
    );
    let stranger = json!({"id": pending(&router, "Synthetic stranger").await.0});
    let host_reject = || {
        request(
            "POST",
            "/remote-auth/owner/reject",
            Some(stranger.clone()),
            Some(&host),
            Some(&host_csrf),
            false,
        )
    };
    assert_eq!(status(&router, host_reject()).await, StatusCode::NO_CONTENT);
    assert_eq!(status(&router, host_reject()).await, StatusCode::NOT_FOUND);
    assert_eq!(
        status(
            &router,
            request(
                "DELETE",
                &plain_path,
                None,
                Some(&admin),
                Some(&admin_csrf),
                false
            ),
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        status(
            &router,
            request("GET", "/remote-auth/me", None, Some(&plain), None, false)
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn hs2_dxm0yn_device_list_long_poll_wakes_on_change_and_rechecks_access() {
    let (_dir, state) = fixture();
    let router = app(state);
    let (admin, _csrf, admin_device) = paired(
        &router,
        "Synthetic tablet",
        json!({"role": "read_write", "admin": true}),
    )
    .await;
    let changes = |after: u64| {
        request(
            "GET",
            &format!("/remote-auth/owner/changes?after={after}"),
            None,
            Some(&admin),
            None,
            false,
        )
    };
    let first = json_body(
        router
            .clone()
            .oneshot(request(
                "GET",
                "/remote-auth/owner",
                None,
                Some(&admin),
                None,
                false,
            ))
            .await
            .unwrap(),
    )
    .await;
    let revision = first["revision"].as_u64().unwrap();
    // A stale cursor (for example from before a server restart) answers at once.
    let stale = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        router.clone().oneshot(changes(revision.wrapping_sub(3))),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(stale.status(), StatusCode::OK);
    // A current cursor waits for a new pairing request, then reports it.
    let waiting = tokio::spawn(router.clone().oneshot(changes(revision)));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!waiting.is_finished());
    pending(&router, "Synthetic phone").await;
    let woke = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(woke.status(), StatusCode::OK);
    let woke = json_body(woke).await;
    let next = woke["revision"].as_u64().unwrap();
    assert_ne!(next, revision);
    assert_eq!(woke["pending"][0]["label"], "Synthetic phone");
    // A session revoked while it waits receives no list.
    let waiting = tokio::spawn(router.clone().oneshot(changes(next)));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let revoke = format!(
        "/remote-auth/owner/devices/{}",
        admin_device["id"].as_str().unwrap()
    );
    assert_eq!(
        status(&router, request("DELETE", &revoke, None, None, None, true)).await,
        StatusCode::NO_CONTENT
    );
    let denied = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
}

/// A channel poll for [`change_feed`] as one browser session (`cookie`), or as the trusted host
/// when `cookie` is absent (HS2-WFNQKA).
fn feed_as<'a>(
    router: &'a axum::Router,
    cookie: Option<&'a str>,
) -> impl FnMut(String) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + 'a>> {
    move |uri: String| {
        Box::pin(async move {
            let response = router
                .clone()
                .oneshot(request("GET", &uri, None, cookie, None, cookie.is_none()))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "GET {uri}");
            json_body(response).await
        })
    }
}

/// The `browser_grants` events emitted after `since` (from now when `None`), through the
/// channels every open page already follows, and the new mark.
async fn grant_events_since(
    router: &axum::Router,
    since: Option<&change_feed::Mark>,
) -> (change_feed::Mark, Vec<Value>) {
    let Some(since) = since else {
        return (change_feed::mark(feed_as(router, None)).await, Vec::new());
    };
    let (events, mark) = change_feed::since(feed_as(router, None), since).await;
    let events = events
        .into_iter()
        .filter(|event| event["kind"] == "browser_grants")
        .collect();
    (mark, events)
}

#[tokio::test]
async fn hs2_a3tdnh_grant_changes_push_a_cursored_event_without_identities() {
    let (_dir, state) = fixture();
    let router = app(state);
    let (_tablet, _csrf, tablet) =
        paired(&router, "Synthetic tablet", json!({"role": "read_write"})).await;
    let (phone_cookie, phone_csrf, _phone) =
        paired(&router, "Synthetic phone", json!({"role": "read_only"})).await;
    let tablet_path = format!(
        "/remote-auth/owner/devices/{}",
        tablet["id"].as_str().unwrap()
    );
    let (mut cursor, _) = grant_events_since(&router, None).await;
    let mut last = 0;

    // A pairing request changes no open page's grants and pushes nothing.
    pending(&router, "Synthetic stranger").await;
    let (next, events) = grant_events_since(&router, Some(&cursor)).await;
    assert!(events.is_empty(), "{events:?}");
    cursor = next;

    // Granting, then removing, each push one cursored event; repeats push again.
    for grant in [
        json!({"admin": true}),
        json!({"local": true}),
        json!({"admin": false, "local": false}),
        json!({"admin": true}),
    ] {
        assert_eq!(
            status(
                &router,
                request("PATCH", &tablet_path, Some(grant), None, None, true)
            )
            .await,
            StatusCode::OK
        );
        let (next, events) = grant_events_since(&router, Some(&cursor)).await;
        assert_eq!(events.len(), 1, "{events:?}");
        let event = &events[0];
        assert!(event["cursor"].as_u64().unwrap() > last, "{event}");
        last = event["cursor"].as_u64().unwrap();
        // Machine-wide and anonymous: no store, device id, or grant values reach other sessions.
        assert_eq!(event["store"], "");
        assert_eq!(event["id"], "");
        assert_eq!(event["slug"], "");
        assert!(event.get("message").is_none());
        cursor = next;
    }

    // A change to an unknown device pushes nothing.
    assert_eq!(
        status(
            &router,
            request(
                "PATCH",
                "/remote-auth/owner/devices/missing",
                Some(json!({"admin": true})),
                None,
                None,
                true
            )
        )
        .await,
        StatusCode::NOT_FOUND
    );
    let (next, events) = grant_events_since(&router, Some(&cursor)).await;
    assert!(events.is_empty(), "{events:?}");
    cursor = next;

    // Revoking a device pushes; revoking it again (already gone) does not.
    for expected in [1, 0] {
        assert_eq!(
            status(
                &router,
                request("DELETE", &tablet_path, None, None, None, true)
            )
            .await,
            StatusCode::NO_CONTENT
        );
        let (next, events) = grant_events_since(&router, Some(&cursor)).await;
        assert_eq!(events.len(), expected, "{events:?}");
        cursor = next;
    }

    // A browser signing itself out pushes, so its other tabs learn the session is gone.
    assert_eq!(
        status(
            &router,
            request(
                "POST",
                "/remote-auth/logout",
                None,
                Some(&phone_cookie),
                Some(&phone_csrf),
                false
            )
        )
        .await,
        StatusCode::NO_CONTENT
    );
    let (next, events) = grant_events_since(&router, Some(&cursor)).await;
    assert_eq!(events.len(), 1, "{events:?}");
    cursor = next;

    // Revoke-all pushes only when it removed a session.
    paired(&router, "Synthetic laptop", json!({"role": "read_only"})).await;
    let (next, _) = grant_events_since(&router, Some(&cursor)).await;
    cursor = next;
    for expected in [1, 0] {
        assert_eq!(
            status(
                &router,
                request(
                    "POST",
                    "/remote-auth/owner/revoke-all",
                    None,
                    None,
                    None,
                    true
                )
            )
            .await,
            StatusCode::NO_CONTENT
        );
        let (next, events) = grant_events_since(&router, Some(&cursor)).await;
        assert_eq!(events.len(), expected, "{events:?}");
        cursor = next;
    }
}

/// Every event one subscriber's channels return after `since` (from now when `None`), polled as
/// the trusted host (`cookie` absent) or as one browser session, plus the new mark (HS2-BZHMEV,
/// HS2-WFNQKA).
async fn poll_as(
    router: &axum::Router,
    cookie: Option<&str>,
    since: Option<&change_feed::Mark>,
) -> (change_feed::Mark, Vec<Value>) {
    match since {
        Some(since) => {
            let (events, mark) = change_feed::since(feed_as(router, cookie), since).await;
            (mark, events)
        }
        None => (change_feed::mark(feed_as(router, cookie)).await, Vec::new()),
    }
}

fn pairing_events(events: &[Value]) -> Vec<&Value> {
    events
        .iter()
        .filter(|event| event["kind"] == "pairing_requests")
        .collect()
}

#[tokio::test]
async fn hs2_bzhmev_pairing_request_events_reach_only_device_managers_over_poll() {
    let (_dir, state) = fixture();
    let router = app(state);
    let (admin, _admin_csrf, admin_device) = paired(
        &router,
        "Synthetic tablet",
        json!({"role": "read_only", "admin": true}),
    )
    .await;
    let (reader, _reader_csrf, _reader_device) =
        paired(&router, "Synthetic phone", json!({"role": "read_write"})).await;
    let (start, _) = poll_as(&router, None, None).await;
    let (admin_start, _) = poll_as(&router, Some(&admin), None).await;
    let (reader_start, _) = poll_as(&router, Some(&reader), None).await;

    // A new request pushes one anonymous event to the host and the admin session.
    let (request_id, challenge) = pending(&router, "Synthetic stranger").await;
    let (host_cursor, host_events) = poll_as(&router, None, Some(&start)).await;
    let host_pairing = pairing_events(&host_events);
    assert_eq!(host_pairing.len(), 1, "{host_events:?}");
    let event = host_pairing[0];
    assert!(event["cursor"].as_u64().is_some(), "{event}");
    assert_eq!(event["store"], "");
    assert_eq!(event["id"], "");
    assert_eq!(event["slug"], "");
    assert!(event.get("message").is_none());
    let wire = event.to_string();
    for secret in [
        request_id.as_str(),
        challenge.as_str(),
        "Synthetic stranger",
        ORIGIN,
    ] {
        assert!(!wire.contains(secret), "event leaked {secret}: {wire}");
    }
    let (_, admin_events) = poll_as(&router, Some(&admin), Some(&admin_start)).await;
    assert_eq!(pairing_events(&admin_events).len(), 1, "{admin_events:?}");

    // A session without the admin grant never sees it.
    let (_, reader_events) = poll_as(&router, Some(&reader), Some(&reader_start)).await;
    assert!(
        pairing_events(&reader_events).is_empty(),
        "{reader_events:?}"
    );

    // Approving and rejecting each push one event; a refused reject pushes none.
    let (second, _) = pending(&router, "Synthetic laptop").await;
    let (mut cursor, _) = poll_as(&router, None, Some(&host_cursor)).await;
    for (path, body, expected) in [
        (
            "/remote-auth/owner/approve",
            json!({"id": request_id, "role": "read_only"}),
            StatusCode::NO_CONTENT,
        ),
        (
            "/remote-auth/owner/reject",
            json!({"id": second}),
            StatusCode::NO_CONTENT,
        ),
        (
            "/remote-auth/owner/reject",
            json!({"id": "missing"}),
            StatusCode::NOT_FOUND,
        ),
    ] {
        assert_eq!(
            status(&router, request("POST", path, Some(body), None, None, true)).await,
            expected
        );
        let (next, events) = poll_as(&router, None, Some(&cursor)).await;
        let want = usize::from(expected == StatusCode::NO_CONTENT);
        assert_eq!(pairing_events(&events).len(), want, "{path}: {events:?}");
        cursor = next;
    }
    // A refused pairing request pushes nothing either.
    let invalid = status(
        &router,
        request(
            "POST",
            "/remote-auth/pair",
            Some(json!({"label": ""})),
            None,
            None,
            false,
        ),
    )
    .await;
    assert_eq!(invalid, StatusCode::UNAUTHORIZED);
    let (_, events) = poll_as(&router, None, Some(&cursor)).await;
    assert!(pairing_events(&events).is_empty(), "{events:?}");

    // Removing the admin grant stops the events at once: the grant is checked per page.
    let admin_path = format!(
        "/remote-auth/owner/devices/{}",
        admin_device["id"].as_str().unwrap()
    );
    assert_eq!(
        status(
            &router,
            request(
                "PATCH",
                &admin_path,
                Some(json!({"admin": false})),
                None,
                None,
                true
            )
        )
        .await,
        StatusCode::OK
    );
    pending(&router, "Synthetic watch").await;
    let (_, demoted) = poll_as(&router, Some(&admin), Some(&cursor)).await;
    assert!(pairing_events(&demoted).is_empty(), "{demoted:?}");
    assert!(
        demoted
            .iter()
            .any(|event| event["kind"] == "browser_grants"),
        "{demoted:?}"
    );

    // A waiting host-channel poll woken by a gated event answers without it.
    let (now, _) = poll_as(&router, Some(&reader), None).await;
    let uri = now.channel_replay_uri("host", 5000);
    let mut waiting =
        Box::pin(
            router
                .clone()
                .oneshot(request("GET", &uri, None, Some(&reader), None, false)),
        );
    assert!(futures_util::poll!(waiting.as_mut()).is_pending());
    pending(&router, "Synthetic speaker").await;
    let response = tokio::time::timeout(std::time::Duration::from_secs(4), waiting)
        .await
        .expect("the gated publish wakes the caught-up host poll")
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let woken = json_body(response).await;
    assert_eq!(woken["reset"], false, "{woken}");
    assert!(
        woken["events"]
            .as_array()
            .unwrap()
            .iter()
            .chain(woken["latest"].as_array().unwrap())
            .all(|event| event["data"]["kind"] != "pairing_requests"),
        "{woken}"
    );
}

type SyncSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// One remote session's socket at `path`, carrying its cookies as a browser upgrade does.
async fn remote_socket(
    addr: std::net::SocketAddr,
    path: &str,
    session: &str,
    csrf: &str,
) -> SyncSocket {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut upgrade = format!("ws://{addr}{path}").into_client_request().unwrap();
    let headers = upgrade.headers_mut();
    headers.insert("origin", ORIGIN.parse().unwrap());
    headers.insert(
        "cookie",
        format!("{session}; hs2_remote_csrf={csrf}")
            .parse()
            .unwrap(),
    );
    tokio_tungstenite::connect_async(upgrade).await.unwrap().0
}

/// The next JSON event a socket delivers.
async fn next_event(socket: &mut SyncSocket) -> Value {
    use futures_util::StreamExt;
    loop {
        let message = tokio::time::timeout(std::time::Duration::from_secs(10), socket.next())
            .await
            .expect("an event arrives")
            .expect("the socket stays open")
            .unwrap();
        if let tokio_tungstenite::tungstenite::Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

/// HS2-7ZX3AC: the `latest` messages a socket sends until `done` holds for all read so far.
/// Each read keeps [`next_event`]'s bound.
async fn latest_until(socket: &mut SyncSocket, done: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    let mut messages = Vec::new();
    while !done(&messages) {
        let message = next_event(socket).await;
        assert_eq!(message["type"], "latest", "{message}");
        messages.push(message);
    }
    messages
}

/// The host channel's latest values one remote session's poll returns for `topics`.
async fn host_latest_as(router: &axum::Router, cookie: &str, topics: &[&str]) -> Vec<Value> {
    let query = topics
        .iter()
        .map(|topic| format!("&topic={topic}"))
        .collect::<String>();
    let page = json_body(
        router
            .clone()
            .oneshot(request(
                "GET",
                &format!("/rt/host/poll?protocol=1&wait_ms=0{query}"),
                None,
                Some(cookie),
                None,
                false,
            ))
            .await
            .unwrap(),
    )
    .await;
    page["latest"].as_array().unwrap().clone()
}

/// HS2-C47C43: the host channel's latest values name the change ring's epoch and cursor, and a
/// remote session loses the kinds withheld from it: pairing requests reach only a device
/// manager, over the socket and the long poll alike. (HS2-WFNQKA: this covers the remote
/// withholding the removed legacy change socket test HS2-SY7XST covered.)
#[tokio::test]
async fn hs2_c47c43_host_latest_values_name_the_ring_and_withhold_pairing_requests() {
    use futures_util::SinkExt;
    let (_dir, state) = fixture();
    let router = app(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = app(state);
    tokio::spawn(async move { axum::serve(listener, served).await.unwrap() });
    let (admin, admin_csrf, _admin_device) = paired(
        &router,
        "Synthetic tablet",
        json!({"role": "read_only", "admin": true}),
    )
    .await;
    let (reader, reader_csrf, reader_device) =
        paired(&router, "Synthetic phone", json!({"role": "read_only"})).await;
    let topics = json!(["pairing_requests:*", "browser_grants:*"]);
    let mut sockets = Vec::new();
    for (session, csrf) in [(&admin, &admin_csrf), (&reader, &reader_csrf)] {
        let mut socket = remote_socket(addr, "/rt/host/ws", session, csrf).await;
        socket
            .send(tokio_tungstenite::tungstenite::Message::Text(
                json!({"type": "hello", "protocol": 1, "topics": topics})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        assert_eq!(next_event(&mut socket).await["type"], "welcome");
        sockets.push(socket);
    }
    // HS2-WFNQKA: the ring's epoch and position, from a synthetic ticket's mirrored event.
    let created = request(
        "POST",
        "/tickets",
        Some(json!({"title": "Synthetic ring probe"})),
        None,
        None,
        true,
    );
    assert_eq!(status(&router, created).await, StatusCode::CREATED);
    let probe = change_feed::all(feed_as(&router, None))
        .await
        .into_iter()
        .rfind(|event| event["kind"] == "created")
        .expect("the ticket write is mirrored");
    let (epoch, before) = (probe["epoch"].clone(), probe["cursor"].as_u64().unwrap());

    pending(&router, "Synthetic stranger").await;
    let reader_path = format!(
        "/remote-auth/owner/devices/{}",
        reader_device["id"].as_str().unwrap()
    );
    let patched = request(
        "PATCH",
        &reader_path,
        Some(json!({"role": "read_write"})),
        None,
        None,
        true,
    );
    assert_eq!(status(&router, patched).await, StatusCode::OK);

    // HS2-7ZX3AC: latest values are per topic. One wake sends every changed topic in topic
    // order, so a slow socket can get `browser_grants` before the earlier pairing request.
    // The manager reads until it has both fresh kinds, in either order.
    let after = |message: &Value, kind: &str, cursor: u64| {
        message["data"]["kind"] == kind && message["data"]["cursor"].as_u64().unwrap() > cursor
    };
    let mut reader_socket = sockets.pop().unwrap();
    let mut admin_socket = sockets.pop().unwrap();
    let admin_seen = latest_until(&mut admin_socket, |messages| {
        ["pairing_requests", "browser_grants"]
            .iter()
            .all(|kind| messages.iter().any(|message| after(message, kind, before)))
    })
    .await;
    // The read-only session reads to the fresh grants. A grants change made after it was
    // seen comes in a later delta, so anything the first delta carried (a leaked pairing
    // request sorts after the grants) arrives before it.
    let mut reader_seen = latest_until(&mut reader_socket, |messages| {
        messages
            .iter()
            .any(|message| after(message, "browser_grants", before))
    })
    .await;
    let first_grants = reader_seen.last().unwrap()["data"]["cursor"]
        .as_u64()
        .unwrap();
    // A third device, paired (one more pairing request) and then regranted: a grants change
    // that touches neither session watched here.
    let (_, _, laptop) = paired(&router, "Synthetic laptop", json!({"role": "read_only"})).await;
    let laptop_path = format!(
        "/remote-auth/owner/devices/{}",
        laptop["id"].as_str().unwrap()
    );
    let regranted = request(
        "PATCH",
        &laptop_path,
        Some(json!({"role": "read_write"})),
        None,
        None,
        true,
    );
    assert_eq!(status(&router, regranted).await, StatusCode::OK);
    reader_seen.extend(
        latest_until(&mut reader_socket, |messages| {
            messages
                .iter()
                .any(|message| after(message, "browser_grants", first_grants))
        })
        .await,
    );
    let kinds = |messages: &[Value]| {
        messages
            .iter()
            .map(|message| message["data"]["kind"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let admin_pairing = admin_seen
        .iter()
        .find(|message| after(message, "pairing_requests", before))
        .expect("the manager follows pairing requests");
    assert_eq!(admin_pairing["topic"], "pairing_requests:");
    assert_eq!(admin_pairing["data"]["epoch"], epoch, "the ring's epoch");
    assert_eq!(reader_seen.last().unwrap()["data"]["epoch"], epoch);
    assert!(
        !kinds(&reader_seen).contains(&"pairing_requests".to_owned()),
        "a read-only session never sees pairing requests: {reader_seen:?}"
    );

    // HS2-7ZX3AC: the reordering, deterministically: a new manager socket's first delta
    // carries the current values in topic order, grants before pairing requests, and the
    // manager still finds its pairing request.
    let mut late = remote_socket(addr, "/rt/host/ws", &admin, &admin_csrf).await;
    late.send(tokio_tungstenite::tungstenite::Message::Text(
        json!({"type": "hello", "protocol": 1, "topics": topics})
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    assert_eq!(next_event(&mut late).await["type"], "welcome");
    let current = latest_until(&mut late, |messages| {
        ["pairing_requests", "browser_grants"]
            .iter()
            .all(|kind| messages.iter().any(|message| after(message, kind, before)))
    })
    .await;
    assert_eq!(
        kinds(&current),
        vec!["browser_grants".to_owned(), "pairing_requests".to_owned()],
        "one delta lists latest values in topic order, not publish order"
    );

    // The long poll withholds them the same way.
    let reader_latest = host_latest_as(
        &router,
        &reader,
        &["pairing_requests:*", "browser_grants:*"],
    )
    .await;
    assert_eq!(kinds(&reader_latest), vec!["browser_grants".to_owned()]);
    let admin_latest = host_latest_as(&router, &admin, &["pairing_requests:*"]).await;
    assert_eq!(kinds(&admin_latest), vec!["pairing_requests".to_owned()]);
}

/// HS2-YDDPN4: a paired device authorizes the machine's server, not one primary store. A
/// device paired while the server ran on store A under the per-store catalog layout keeps
/// working after the server restarts on store B, and a device paired on B then works when the
/// server returns to A. Revoking on B holds on A.
#[tokio::test]
async fn hs2_yddpn4_restart_on_another_primary_store_keeps_paired_devices() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let store_a = FsStore::init_git(dir.path().join("a.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let store_b = FsStore::init_git(dir.path().join("b.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let legacy = home.join("remote-auth").join(format!(
        "{}.json",
        hotsheet_server::multistore::store_url_id(&store_a)
    ));
    let old_layout = app(AppState::new(store_a.clone(), SECRET.into())
        .unwrap()
        .with_machine_home(&home)
        .with_remote_auth(&legacy)
        .unwrap());
    let (tablet, _, tablet_device) = paired(
        &old_layout,
        "Synthetic tablet",
        json!({"role": "read_write"}),
    )
    .await;
    drop(old_layout);
    let legacy_bytes = std::fs::read(&legacy).unwrap();

    let on_b = AppState::new(store_b, SECRET.into())
        .unwrap()
        .with_machine_home(&home)
        .with_machine_remote_auth()
        .unwrap();
    assert_eq!(
        on_b.remote_auth().unwrap().migration().merged,
        vec![legacy.file_name().unwrap().to_string_lossy().into_owned()]
    );
    let on_b = app(on_b);
    let me = |cookie: &str| request("GET", "/remote-auth/me", None, Some(cookie), None, false);
    assert_eq!(status(&on_b, me(&tablet)).await, StatusCode::OK);
    let (phone, _, phone_device) =
        paired(&on_b, "Synthetic phone", json!({"role": "read_only"})).await;
    drop(on_b);

    let on_a = AppState::new(store_a, SECRET.into())
        .unwrap()
        .with_machine_home(&home)
        .with_machine_remote_auth()
        .unwrap();
    assert!(on_a.remote_auth().unwrap().migration().merged.is_empty());
    let on_a = app(on_a);
    assert_eq!(status(&on_a, me(&tablet)).await, StatusCode::OK);
    assert_eq!(status(&on_a, me(&phone)).await, StatusCode::OK);
    let listed = json_body(
        on_a.clone()
            .oneshot(request("GET", "/remote-auth/owner", None, None, None, true))
            .await
            .unwrap(),
    )
    .await;
    let ids: Vec<_> = listed["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|device| device["id"].clone())
        .collect();
    assert!(ids.contains(&tablet_device["id"]) && ids.contains(&phone_device["id"]));
    // The per-store file stays untouched for an older server.
    assert_eq!(std::fs::read(&legacy).unwrap(), legacy_bytes);

    // Two servers on different primary stores share the catalog: a revocation through one
    // holds in the other at its next request.
    let store_b = FsStore::open(dir.path().join("b.hs2")).unwrap();
    let on_b = app(AppState::new(store_b, SECRET.into())
        .unwrap()
        .with_machine_home(&home)
        .with_machine_remote_auth()
        .unwrap());
    let revoked = on_b
        .clone()
        .oneshot(request(
            "DELETE",
            &format!(
                "/remote-auth/owner/devices/{}",
                tablet_device["id"].as_str().unwrap()
            ),
            None,
            None,
            None,
            true,
        ))
        .await
        .unwrap();
    assert!(revoked.status().is_success(), "{}", revoked.status());
    let refused = on_a.clone().oneshot(me(&tablet)).await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(json_body(refused).await["code"], "session_revoked");
    assert_eq!(status(&on_a, me(&phone)).await, StatusCode::OK);
}

/// HS2-Q5FFWN: two servers on different primary stores share one machine home. A device-list
/// long poll on server B, which receives no other request, answers with the change when server
/// A pairs or revokes a device, and B's own watch reads it from the real platform file event on
/// the shared catalog. A's idle-activity write reaches B's watch and changes nothing, and
/// repeated changes each reach the next poll. (HS2-SYKMQ5: the wake before the poll's limit is
/// pinned by the in-process watch tests; a loaded `fseventsd` can hold this real event longer.)
#[tokio::test]
async fn hs2_q5ffwn_device_list_long_poll_wakes_when_another_server_changes_the_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let server = |store: &str| {
        let store = FsStore::init_git(dir.path().join(store), &StoreMetadata::new("SYN")).unwrap();
        AppState::new(store, SECRET.into())
            .unwrap()
            .with_machine_home(&home)
            .with_machine_remote_auth()
            .unwrap()
    };
    let (state_a, state_b) = (server("a.hs2"), server("b.hs2"));
    let auth_a = state_a.remote_auth().unwrap().clone();
    let auth_b = state_b.remote_auth().unwrap().clone();
    // The platform stream is proven before the first change, so every wake below is an event.
    let mut reads = auth_b
        .watch_reads()
        .expect("the machine catalog is watched");
    tokio::time::timeout(hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND, async {
        while !auth_b.watch_is_live() {
            reads.changed().await.unwrap();
        }
    })
    .await
    .expect("the catalog watch goes live");
    let (on_a, on_b) = (app(state_a), app(state_b));
    let list = |router: &axum::Router| {
        let router = router.clone();
        async move {
            json_body(
                router
                    .oneshot(request("GET", "/remote-auth/owner", None, None, None, true))
                    .await
                    .unwrap(),
            )
            .await
        }
    };
    let poll = |after: u64| {
        tokio::spawn(on_b.clone().oneshot(request(
            "GET",
            &format!("/remote-auth/owner/changes?after={after}"),
            None,
            None,
            None,
            true,
        )))
    };
    // HS2-SYKMQ5: a loaded Mac's `fseventsd` can hold a proven stream's event past the poll's
    // limit, when the poll answers from its request-time reload instead. So each step proves
    // the two halves separately, at the shared loaded-Mac bound: B's own watch reads the
    // catalog after A's change (only the watch thread counts `watch_reads`; no request does),
    // and B's poll answers with the change. That the poll answers on the wake itself, before
    // its limit, is pinned deterministically by the in-process tests in
    // `src/remote_auth/watch.rs`.
    let answered = |waiting: tokio::task::JoinHandle<
        Result<axum::response::Response, std::convert::Infallible>,
    >| async move {
        let response: axum::response::Response =
            tokio::time::timeout(hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND, waiting)
                .await
                .expect("the poll answers")
                .unwrap()
                .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        json_body(response).await
    };
    let watch_read_after = |before: u64| {
        let mut reads = auth_b.watch_reads().unwrap();
        async move {
            tokio::time::timeout(
                hotsheet_jobs::watch::REAL_STREAM_TEST_BOUND,
                reads.wait_for(|count| *count > before),
            )
            .await
            .expect("B's watch reads A's change")
            .unwrap();
        }
    };
    let reads_now = || *auth_b.watch_reads().unwrap().borrow();
    let woken = |waiting, before| async move {
        let listed = answered(waiting).await;
        watch_read_after(before).await;
        listed
    };
    let ids = |listed: &Value| -> Vec<Value> {
        listed["devices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|device| device["id"].clone())
            .collect()
    };

    // A pairing through A reaches B's watch and B's poll: first with the pending request,
    // then with each step until the device is listed.
    let cursor = list(&on_b).await["revision"].as_u64().unwrap();
    let waiting = poll(cursor);
    let before = reads_now();
    let (tablet, _, tablet_device) =
        paired(&on_a, "Synthetic tablet", json!({"role": "read_write"})).await;
    let mut listed = woken(waiting, before).await;
    assert_ne!(listed["revision"].as_u64().unwrap(), cursor);
    while !ids(&listed).contains(&tablet_device["id"]) {
        listed = woken(poll(listed["revision"].as_u64().unwrap()), before).await;
    }

    // A repeated change, another pairing through A, reaches the next poll.
    let cursor = listed["revision"].as_u64().unwrap();
    let waiting = poll(cursor);
    let before = reads_now();
    let (_phone, _, phone_device) =
        paired(&on_a, "Synthetic phone", json!({"role": "read_only"})).await;
    let mut listed = woken(waiting, before).await;
    assert_ne!(listed["revision"].as_u64().unwrap(), cursor);
    while !ids(&listed).contains(&phone_device["id"]) {
        listed = woken(poll(listed["revision"].as_u64().unwrap()), before).await;
    }

    // A's idle-activity write reaches B's watch and the poll keeps waiting.
    let cursor = listed["revision"].as_u64().unwrap();
    let waiting = poll(cursor);
    let before = reads_now();
    let token = tablet.split_once('=').unwrap().1;
    let later = auth_a.now() + hotsheet_server::remote_auth::ACTIVITY_PERSIST_INTERVAL + 1;
    let writes = *auth_a.writes().borrow();
    auth_a
        .authorize(token, None, None, false, later)
        .unwrap()
        .unwrap();
    assert_eq!(
        *auth_a.writes().borrow(),
        writes + 1,
        "activity was persisted"
    );
    watch_read_after(before).await;
    assert_eq!(auth_b.revision(), cursor, "bookkeeping wakes nothing");
    // A poll that reached its limit meanwhile answered nothing new; the next one waits.
    let waiting = if waiting.is_finished() {
        let listed = answered(waiting).await;
        assert_eq!(
            listed["revision"].as_u64().unwrap(),
            cursor,
            "nothing changed"
        );
        poll(cursor)
    } else {
        waiting
    };
    let before = reads_now();

    // A revocation through A wakes the same poll and holds on B.
    let revoked = on_a
        .clone()
        .oneshot(request(
            "DELETE",
            &format!(
                "/remote-auth/owner/devices/{}",
                tablet_device["id"].as_str().unwrap()
            ),
            None,
            None,
            None,
            true,
        ))
        .await
        .unwrap();
    assert!(revoked.status().is_success(), "{}", revoked.status());
    let listed = woken(waiting, before).await;
    assert_ne!(listed["revision"].as_u64().unwrap(), cursor);
    let refused = on_b
        .clone()
        .oneshot(request(
            "GET",
            "/remote-auth/me",
            None,
            Some(&tablet),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(json_body(refused).await["code"], "session_revoked");
}

/// One write to the primary store with exactly the given credential headers.
fn write_with(headers: &[(&str, &str)]) -> Request<Body> {
    let mut req = Request::builder()
        .method("POST")
        .uri("/tickets")
        .header(header::CONTENT_TYPE, "application/json");
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    req.body(Body::from(
        json!({"title": "Synthetic bearer write"}).to_string(),
    ))
    .unwrap()
}

/// HS2-AW2AKF: a paired machine presents its session as an `Authorization: Bearer` header
/// and writes without browser Origin and CSRF proof; the cookie form still needs both, so a
/// cross-site browser request carrying the cookie stays refused.
#[tokio::test]
async fn hs2_aw2akf_bearer_writes_without_browser_proof_while_cookie_writes_need_it() {
    let (_dir, state) = fixture();
    let router = app(state);
    let (cookie, csrf, _) =
        paired(&router, "Synthetic machine", json!({"role": "read_write"})).await;
    let token = cookie.split_once('=').unwrap().1.to_owned();
    let bearer = format!("Bearer {token}");
    let refusal = |response: axum::response::Response| async move {
        let status = response.status();
        (status, json_body(response).await["code"].clone())
    };
    let send = |request| router.clone().oneshot(request);
    // The browser form: the cookie alone, or with Origin but no CSRF, writes nothing.
    assert_eq!(
        refusal(send(write_with(&[("cookie", &cookie)])).await.unwrap()).await,
        (StatusCode::UNAUTHORIZED, json!("session_invalid"))
    );
    assert_eq!(
        refusal(
            send(write_with(&[("cookie", &cookie), ("origin", ORIGIN)]))
                .await
                .unwrap()
        )
        .await,
        (StatusCode::FORBIDDEN, json!("csrf_required"))
    );
    assert_eq!(
        refusal(
            send(write_with(&[
                ("cookie", &cookie),
                ("origin", "http://elsewhere.example"),
                ("x-hotsheet-csrf", &csrf),
            ]))
            .await
            .unwrap()
        )
        .await,
        (StatusCode::UNAUTHORIZED, json!("session_invalid"))
    );
    // The CSRF token presented as a bearer is no session: the cookie form decides, and
    // without its proof it refuses.
    let csrf_as_bearer = format!("Bearer {csrf}");
    assert_eq!(
        refusal(
            send(write_with(&[
                ("cookie", &cookie),
                ("origin", ORIGIN),
                ("authorization", &csrf_as_bearer),
            ]))
            .await
            .unwrap()
        )
        .await,
        (StatusCode::FORBIDDEN, json!("csrf_required"))
    );
    assert_eq!(
        refusal(
            send(write_with(&[("authorization", "Bearer not-a-session")]))
                .await
                .unwrap()
        )
        .await,
        (StatusCode::UNAUTHORIZED, json!("session_invalid"))
    );
    // The full browser proof and the bearer each write.
    let browser = send(write_with(&[
        ("cookie", &cookie),
        ("origin", ORIGIN),
        ("x-hotsheet-csrf", &csrf),
    ]))
    .await
    .unwrap();
    assert!(browser.status().is_success(), "{}", browser.status());
    let machine = send(write_with(&[("authorization", &bearer)]))
        .await
        .unwrap();
    assert!(machine.status().is_success(), "{}", machine.status());
    // The peer narrows the device to read-only: the bearer still reads and is refused
    // writes with the read-only code.
    let device = json_body(
        send(request("GET", "/remote-auth/owner", None, None, None, true))
            .await
            .unwrap(),
    )
    .await;
    let id = device["devices"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        status(
            &router,
            request(
                "PATCH",
                &format!("/remote-auth/owner/devices/{id}"),
                Some(json!({"role": "read_only"})),
                None,
                None,
                true,
            ),
        )
        .await,
        StatusCode::OK
    );
    let read = Request::builder()
        .uri("/tickets")
        .header("authorization", &bearer)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(read).await.unwrap().status(), StatusCode::OK);
    assert_eq!(
        refusal(
            send(write_with(&[("authorization", &bearer)]))
                .await
                .unwrap()
        )
        .await,
        (StatusCode::FORBIDDEN, json!("read_only"))
    );
    // Revocation ends the bearer as it ends the cookie.
    assert_eq!(
        status(
            &router,
            request(
                "DELETE",
                &format!("/remote-auth/owner/devices/{id}"),
                None,
                None,
                None,
                true,
            ),
        )
        .await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        refusal(
            send(write_with(&[("authorization", &bearer)]))
                .await
                .unwrap()
        )
        .await,
        (StatusCode::UNAUTHORIZED, json!("session_revoked"))
    );
}

#[tokio::test]
async fn hs2_2rzvff_plugin_management_and_status_events_require_host_access() {
    let (dir, state) = fixture();
    let package = dir.path().join("home/plugins/synthetic");
    std::fs::create_dir_all(&package).unwrap();
    let binary = package.join("probe");
    std::fs::write(&binary, b"synthetic disclosure only").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(
        package.join("manifest.toml"),
        r#"
id = "synthetic"
display_name = "Synthetic diagnostics"
version = "1.0.0"
protocol = { min = 1, max = 1 }
capabilities = ["diagnostics"]

[executable]
program = "probe"
"#,
    )
    .unwrap();
    let digest = hotsheet_plugin_host::TrustStore::digest(&package).unwrap();
    let router = app(state);
    let (reader, reader_csrf, _) = paired(
        &router,
        "Synthetic reader",
        json!({"role":"read_write","admin":true}),
    )
    .await;
    let (operator, operator_csrf, _) = paired(
        &router,
        "Synthetic host",
        json!({"role":"read_write","local":true}),
    )
    .await;
    let (start, _) = poll_as(&router, None, None).await;

    for (method, path, body) in [
        ("GET", "/plugins", None),
        (
            "POST",
            "/plugins/synthetic/trust",
            Some(json!({"digest":digest})),
        ),
        ("POST", "/plugins/synthetic/verify", None),
        ("POST", "/plugins/synthetic/reset-circuit", None),
    ] {
        assert_eq!(
            status(
                &router,
                request(method, path, body, Some(&reader), Some(&reader_csrf), false)
            )
            .await,
            StatusCode::FORBIDDEN,
            "an admin without host access may not use {path}"
        );
    }
    assert_eq!(
        status(
            &router,
            request(
                "POST",
                "/plugins/synthetic/trust",
                Some(json!({"digest":digest})),
                Some(&operator),
                Some(&operator_csrf),
                false,
            )
        )
        .await,
        StatusCode::NO_CONTENT
    );
    let (_, host_events) = poll_as(&router, Some(&operator), Some(&start)).await;
    assert!(
        host_events
            .iter()
            .any(|change| change["kind"] == "code_plugins_changed")
    );
    let (_, reader_events) = poll_as(&router, Some(&reader), Some(&start)).await;
    assert!(
        reader_events
            .iter()
            .all(|change| change["kind"] != "code_plugins_changed")
    );
}

/// HS2-6GZ1XX: Download Renewal hands an approved renewal over once, to the trusted host or an
/// admin session with the local grant, as the private pairing bundle `cert export` writes.
#[tokio::test]
async fn hs2_6gz1xx_download_renewal_is_one_time_and_needs_host_access() {
    const DAY: i64 = 24 * 60 * 60;
    let dir = tempfile::tempdir().unwrap();
    let tls = hotsheet_tls::Paths::at(dir.path().join("tls"));
    hotsheet_tls::init_ca(&tls, &[]).unwrap();
    let old = hotsheet_tls::issue_device(&tls, "synthetic-tablet").unwrap();
    hotsheet_tls::issue_device(&tls, "synthetic-desk").unwrap();
    // The server's clock runs past the tablet's 90-day certificate, so its renewal needs export.
    let clock = hotsheet_server::remote_auth::ManualClock::new(
        time::OffsetDateTime::now_utc().unix_timestamp() + 100 * DAY,
    );
    let store = FsStore::init_git(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_remote_auth(dir.path().join("home/remote-auth.json"))
        .unwrap()
        .with_remote_auth_clock(clock.clock())
        .with_tls_dir(&tls.dir);
    let router = app(state);
    let row = |list: &Value, name: &str| {
        list["certificates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .cloned()
            .unwrap()
    };
    let list = || async {
        json_body(
            router
                .clone()
                .oneshot(request("GET", "/remote-auth/owner", None, None, None, true))
                .await
                .unwrap(),
        )
        .await
    };
    let renew = "/remote-auth/owner/certificates/synthetic-tablet/renew";
    let approved = router
        .clone()
        .oneshot(request("POST", renew, None, None, None, true))
        .await
        .unwrap();
    assert_eq!(approved.status(), StatusCode::OK);
    let approved = json_body(approved).await;
    assert_eq!(approved["state"], "export_needed");
    assert_eq!(approved["renewal_exported_at"], Value::Null);

    let (plain, plain_csrf, _) =
        paired(&router, "Synthetic phone", json!({"role": "read_write"})).await;
    let (admin, admin_csrf, _) = paired(
        &router,
        "Synthetic tablet browser",
        json!({"role": "read_write", "admin": true}),
    )
    .await;
    let (host, host_csrf, _) = paired(
        &router,
        "Synthetic Mac",
        json!({"role": "read_write", "admin": true, "local": true}),
    )
    .await;
    let export = "/remote-auth/owner/certificates/synthetic-tablet/export";

    // Refusals: no credential, an ordinary session, an admin over the network without the
    // local grant, a missing CSRF proof, and a GET. None of them consumes the export.
    let refused = |method: &str, cookie: Option<&str>, csrf: Option<&str>| {
        request(method, export, None, cookie, csrf, false)
    };
    assert_eq!(
        status(&router, refused("POST", None, None)).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        status(&router, refused("POST", Some(&plain), Some(&plain_csrf))).await,
        StatusCode::FORBIDDEN
    );
    let remote_admin = router
        .clone()
        .oneshot(refused("POST", Some(&admin), Some(&admin_csrf)))
        .await
        .unwrap();
    assert_eq!(remote_admin.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        json_body(remote_admin).await["code"],
        "host_access_required"
    );
    assert_eq!(
        status(&router, refused("POST", Some(&host), None)).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(&router, refused("GET", Some(&host), Some(&host_csrf))).await,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        row(&list().await, "synthetic-tablet")["state"],
        "export_needed"
    );

    // Unknown, malformed and unapproved certificates.
    for (path, code) in [
        (
            "/remote-auth/owner/certificates/synthetic-ghost/export",
            StatusCode::CONFLICT,
        ),
        (
            "/remote-auth/owner/certificates/..%2Fescape/export",
            StatusCode::NOT_FOUND,
        ),
        (
            "/remote-auth/owner/certificates/synthetic-desk/export",
            StatusCode::CONFLICT,
        ),
    ] {
        let answer = router
            .clone()
            .oneshot(request("POST", path, None, None, None, true))
            .await
            .unwrap();
        assert_eq!(answer.status(), code, "{path}");
        if code == StatusCode::CONFLICT {
            assert_eq!(json_body(answer).await["code"], "no_renewal", "{path}");
        }
    }

    // The local-grant admin downloads it once.
    let revision = list().await["revision"].as_u64().unwrap();
    let downloaded = router
        .clone()
        .oneshot(request(
            "POST",
            export,
            None,
            Some(&host),
            Some(&host_csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(downloaded.status(), StatusCode::OK);
    let headers = downloaded.headers().clone();
    assert_eq!(headers[header::CONTENT_TYPE], "application/json");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"synthetic-tablet-renewal.json\""
    );
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let bundle = json_body(downloaded).await;
    assert_eq!(bundle["format"], "hotsheet-pairing-bundle/v1");
    assert_eq!(bundle["device"], "synthetic-tablet");
    let credentials = &bundle["credentials"];
    assert!(
        credentials["client_key_pem"]
            .as_str()
            .unwrap()
            .contains("PRIVATE KEY")
    );
    let leaf = credentials["client_certificate_pem"].as_str().unwrap();
    assert_ne!(
        leaf, old.cert_pem,
        "the renewed certificate, not the expired one"
    );
    assert_eq!(credentials["ca_pem"].as_str().unwrap(), old.ca_pem);
    // The same bundle the desktop's Import Pairing Bundle and `remote review` read.
    let input =
        hotsheet_remotes::read_remote_credential_input(bundle.to_string().as_bytes()).unwrap();
    assert!(input.server_id.is_some());

    // The row now waits for the device, managers hear about it, and a second download is
    // refused without key material.
    let listed = list().await;
    assert!(listed["revision"].as_u64().unwrap() > revision);
    let tablet = row(&listed, "synthetic-tablet");
    assert_eq!(tablet["state"], "awaiting_device");
    assert_eq!(tablet["renewal_exported_at"], json!(clock.now()));
    let again = router
        .clone()
        .oneshot(request("POST", export, None, None, None, true))
        .await
        .unwrap();
    assert_eq!(again.status(), StatusCode::CONFLICT);
    let again = again.into_body().collect().await.unwrap().to_bytes();
    let again = String::from_utf8_lossy(&again);
    assert!(again.contains("already_exported"));
    assert!(!again.contains("PRIVATE KEY"));

    // Renew Certificate issues a fresh one, which downloads once more.
    let renewed = router
        .clone()
        .oneshot(request("POST", renew, None, None, None, true))
        .await
        .unwrap();
    assert_eq!(json_body(renewed).await["state"], "export_needed");
    assert_eq!(
        status(&router, request("POST", export, None, None, None, true)).await,
        StatusCode::OK
    );
}

/// HS2-KQ8NEP: Download Renewal as `.p12`: the same one-time export as the pairing bundle,
/// under the same host-access check, answered as JSON with the archive and a generated
/// passphrase, never cached. Either format consumes the export for both.
#[tokio::test]
async fn hs2_kq8nep_download_renewal_as_p12_is_one_time_in_either_format() {
    const DAY: i64 = 24 * 60 * 60;
    let dir = tempfile::tempdir().unwrap();
    let tls = hotsheet_tls::Paths::at(dir.path().join("tls"));
    hotsheet_tls::init_ca(&tls, &[]).unwrap();
    let old = hotsheet_tls::issue_device(&tls, "synthetic-tablet").unwrap();
    let clock = hotsheet_server::remote_auth::ManualClock::new(
        time::OffsetDateTime::now_utc().unix_timestamp() + 100 * DAY,
    );
    let store = FsStore::init_git(dir.path().join("store"), &StoreMetadata::new("SYN")).unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_remote_auth(dir.path().join("home/remote-auth.json"))
        .unwrap()
        .with_remote_auth_clock(clock.clock())
        .with_tls_dir(&tls.dir);
    let router = app(state);
    let renew = "/remote-auth/owner/certificates/synthetic-tablet/renew";
    let p12 = "/remote-auth/owner/certificates/synthetic-tablet/export-p12";
    let bundle = "/remote-auth/owner/certificates/synthetic-tablet/export";
    // Nothing approved yet: refused without consuming anything.
    let early = router
        .clone()
        .oneshot(request("POST", p12, None, None, None, true))
        .await
        .unwrap();
    assert_eq!(early.status(), StatusCode::CONFLICT);
    assert_eq!(json_body(early).await["code"], "no_renewal");
    assert_eq!(
        status(&router, request("POST", renew, None, None, None, true)).await,
        StatusCode::OK
    );

    // The same host-access check as the bundle: an admin over the network is refused.
    let (admin, admin_csrf, _) = paired(
        &router,
        "Synthetic tablet browser",
        json!({"role": "read_write", "admin": true}),
    )
    .await;
    let (host, host_csrf, _) = paired(
        &router,
        "Synthetic Mac",
        json!({"role": "read_write", "admin": true, "local": true}),
    )
    .await;
    let remote_admin = router
        .clone()
        .oneshot(request(
            "POST",
            p12,
            None,
            Some(&admin),
            Some(&admin_csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(remote_admin.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        json_body(remote_admin).await["code"],
        "host_access_required"
    );
    assert_eq!(
        status(
            &router,
            request("GET", p12, None, Some(&host), Some(&host_csrf), false)
        )
        .await,
        StatusCode::METHOD_NOT_ALLOWED
    );

    let downloaded = router
        .clone()
        .oneshot(request(
            "POST",
            p12,
            None,
            Some(&host),
            Some(&host_csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(downloaded.status(), StatusCode::OK);
    let headers = downloaded.headers().clone();
    assert_eq!(headers[header::CONTENT_TYPE], "application/json");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::PRAGMA], "no-cache");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    let answer = json_body(downloaded).await;
    assert_eq!(answer["file_name"], "synthetic-tablet-renewal.p12");
    assert_eq!(answer["media_type"], "application/x-pkcs12");
    assert_eq!(answer["friendly_name"], "synthetic-tablet");
    assert!(
        answer["algorithm"]
            .as_str()
            .unwrap()
            .contains("3-KeyTripleDES")
    );
    let passphrase = answer["passphrase"].as_str().unwrap();
    assert_eq!(passphrase.len(), 29);
    use base64::Engine as _;
    let archive = base64::engine::general_purpose::STANDARD
        .decode(answer["p12_base64"].as_str().unwrap())
        .unwrap();
    let keystore = p12_keystore::KeyStore::from_pkcs12(&archive, passphrase).unwrap();
    let (alias, chain) = keystore.private_key_chain().unwrap();
    assert_eq!(alias, "synthetic-tablet");
    assert_eq!(chain.chain().len(), 2);
    assert_eq!(
        hotsheet_tls::fingerprint_of_der(chain.chain()[0].as_der()),
        answer["fingerprint"].as_str().unwrap()
    );
    assert_ne!(
        answer["fingerprint"].as_str().unwrap(),
        old.fingerprint,
        "the renewed certificate, not the expired one"
    );
    // The passphrase is nowhere in the host's files.
    for path in [dir.path().join("tls"), dir.path().join("home")] {
        for entry in walk(&path) {
            let bytes = std::fs::read(&entry).unwrap_or_default();
            assert!(
                !String::from_utf8_lossy(&bytes).contains(passphrase),
                "{}",
                entry.display()
            );
        }
    }

    // One export per approval, in either format.
    for path in [p12, bundle] {
        let again = router
            .clone()
            .oneshot(request("POST", path, None, None, None, true))
            .await
            .unwrap();
        assert_eq!(again.status(), StatusCode::CONFLICT, "{path}");
        let again = again.into_body().collect().await.unwrap().to_bytes();
        let again = String::from_utf8_lossy(&again);
        assert!(again.contains("already_exported"), "{again}");
        assert!(!again.contains("passphrase"), "{again}");
    }

    // A fresh renewal downloaded as a bundle consumes the .p12 too.
    assert_eq!(
        status(&router, request("POST", renew, None, None, None, true)).await,
        StatusCode::OK
    );
    assert_eq!(
        status(&router, request("POST", bundle, None, None, None, true)).await,
        StatusCode::OK
    );
    assert_eq!(
        status(&router, request("POST", p12, None, None, None, true)).await,
        StatusCode::CONFLICT
    );
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[tokio::test]
async fn hs2_kq8nep_initial_enrollment_requires_host_access_and_csrf() {
    let (dir, state) = fixture();
    let tls = hotsheet_tls::Paths::at(dir.path().join("tls"));
    hotsheet_tls::init_ca(&tls, &[]).unwrap();
    let router = app(state.with_tls_dir(&tls.dir));
    let (admin, admin_csrf, _) = paired(
        &router,
        "Synthetic admin",
        json!({"role":"read_write","admin":true}),
    )
    .await;
    let (host, host_csrf, _) = paired(
        &router,
        "Synthetic local admin",
        json!({"role":"read_write","admin":true,"local":true}),
    )
    .await;
    let route = "/remote-auth/owner/enrollment";
    let body =
        json!({"name":"synthetic-phone","role":"read_only","ttl_seconds":60,"host":"127.0.0.1"});
    let denied = router
        .clone()
        .oneshot(request(
            "POST",
            route,
            Some(body.clone()),
            Some(&admin),
            Some(&admin_csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(json_body(denied).await["code"], "host_access_required");
    let denied = router
        .clone()
        .oneshot(request(
            "POST",
            route,
            Some(body.clone()),
            Some(&host),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let started = router
        .clone()
        .oneshot(request(
            "POST",
            route,
            Some(body),
            Some(&host),
            Some(&host_csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(started.status(), StatusCode::CREATED);
    let started = json_body(started).await;
    let cancel = format!("{route}/{}", started["id"].as_str().unwrap());
    let admin_list = router
        .clone()
        .oneshot(request(
            "GET",
            "/remote-auth/owner",
            None,
            Some(&admin),
            None,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(admin_list.status(), StatusCode::OK);
    let admin_list = json_body(admin_list).await;
    assert!(admin_list.get("enrollment").is_none());
    assert!(admin_list.get("enrollment_hosts").is_none());
    assert!(admin_list.get("enrollment_epoch").is_none());
    assert!(admin_list.get("enrollment_history").is_none());
    let denied = router
        .clone()
        .oneshot(request(
            "DELETE",
            &cancel,
            None,
            Some(&admin),
            Some(&admin_csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let cancelled = router
        .oneshot(request(
            "DELETE",
            &cancel,
            None,
            Some(&host),
            Some(&host_csrf),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(cancelled.status(), StatusCode::NO_CONTENT);
    assert!(hotsheet_tls::enrollment::check_name(&tls, "synthetic-phone").is_ok());
}
