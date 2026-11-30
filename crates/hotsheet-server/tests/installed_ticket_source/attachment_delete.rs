use std::net::TcpListener;

use serde_json::{Value, json};

use super::{
    CONNECTION, ISSUE, SECRET, attachment_issue, check_attachment_route, serve_read, serve_request,
};

#[test]
fn hs2_5p32mr_installed_attachment_deletion_preserves_validation_and_cleanup() {
    check_attachment_route(serve_deletions, assert_deletions);
}

fn assert_deletions(agent: &ureq::Agent, routes: &str) {
    let delete = |url: &str| agent.delete(url).set("x-hotsheet-secret", SECRET);
    let bad_ticket = routes.replace("SYNTH-42", "malformed%20key");
    for (route, bad) in [(routes, "not-numeric"), (&bad_ticket, "51")] {
        let error = delete(&format!("{route}/{bad}"))
            .call()
            .expect_err("invalid provider ID must be refused");
        let ureq::Error::Status(400, response) = error else {
            panic!("expected typed invalid-ID response, got {error}");
        };
        let body: Value = serde_json::from_reader(response.into_reader()).unwrap();
        let invalid_id = if route == routes {
            bad
        } else {
            "malformed key"
        };
        assert_eq!(
            body["error"],
            format!("invalid native id '{invalid_id}' for the jira provider")
        );
    }

    assert!(matches!(
        delete(&format!("{routes}/52")).call(),
        Err(ureq::Error::Status(404, _))
    ));
    for id in ["51", "53"] {
        let response = delete(&format!("{routes}/{id}")).call().unwrap();
        assert_eq!(response.status(), 200);
        let body: Value = serde_json::from_reader(response.into_reader()).unwrap();
        assert_eq!(body["store"], CONNECTION);
        assert_eq!(body["qualified_id"], format!("{CONNECTION}:SYNTH-42"));
        assert_eq!(body["attachments"].as_array().unwrap().len(), 0);
    }
    assert!(matches!(
        delete(&format!("{routes}/53")).call(),
        Err(ureq::Error::Status(404, _))
    ));
}

fn attachment(id: &str, filename: &str) -> Value {
    json!({"id":id,"filename":filename,"created":"2026-01-01T00:00:00Z"})
}

fn serve_deletions(listener: &TcpListener, auth: (&str, &str)) {
    let current = json!({
        "fields":{"attachment":[attachment("51","proof.png"),attachment("52","hotsheet-51-crop-synthetic.png")]},
        "properties":{"hotsheet.attachment.51":{"rendition_id":"52"}}
    })
    .to_string();
    // The first lookup targets a hidden rendition. Only its visible owner can be deleted.
    serve_read(listener, ISSUE, &current, auth);
    serve_read(listener, ISSUE, &current, auth);
    for path in [
        "/rest/api/3/attachment/51".to_owned(),
        "/rest/api/3/attachment/52".to_owned(),
        format!("{ISSUE}/properties/hotsheet.attachment.51"),
    ] {
        serve_request(listener, "DELETE", &path, "{}", auth);
    }
    let empty_issue = attachment_issue(&json!([]));
    let empty_comments = r#"{"total":0,"comments":[]}"#;
    let comment_path = format!("{ISSUE}/comment");
    serve_read(listener, ISSUE, &empty_issue, auth);
    serve_read(listener, &comment_path, empty_comments, auth);

    // After a partial delete, the original is already absent and must not be deleted again.
    let partial = json!({
        "fields":{"attachment":[attachment("54","hotsheet-53-crop-synthetic.png")]},
        "properties":{"hotsheet.attachment.53":{"rendition_id":"54"}}
    })
    .to_string();
    serve_read(listener, ISSUE, &partial, auth);
    serve_request(listener, "DELETE", "/rest/api/3/attachment/54", "{}", auth);
    serve_request(
        listener,
        "DELETE",
        &format!("{ISSUE}/properties/hotsheet.attachment.53"),
        "{}",
        auth,
    );
    serve_read(listener, ISSUE, &empty_issue, auth);
    serve_read(listener, &comment_path, empty_comments, auth);
    serve_read(
        listener,
        ISSUE,
        r#"{"fields":{"attachment":[]},"properties":{}}"#,
        auth,
    );
}
