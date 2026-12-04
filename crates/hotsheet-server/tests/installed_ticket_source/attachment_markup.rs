use std::net::TcpListener;

use serde_json::{Value, json};

use crate::AnswerStatus as _;

use super::{
    CONNECTION, ISSUE, SECRET, attachment_issue, check_attachment_route, read_synthetic_request,
    respond, serve_read,
};

#[test]
fn hs2_5p32mr_installed_attachment_markup_preserves_revision_and_validation() {
    check_attachment_route(serve_markup, assert_markup);
}

fn annotation(id: &str) -> Value {
    json!({
        "id":id, "x":1000, "y":1200, "width":1900, "height":2000,
        "text":"Synthetic annotation", "intents":["comment"]
    })
}

fn assert_markup(agent: &ureq::Agent, routes: &str) {
    let put = |routes: &str, id: &str, revision: &str, annotations: &[Value]| {
        let response = agent
            .put(&format!("{routes}/{id}/markup"))
            .header("x-hotsheet-secret", SECRET)
            .header("Content-Type", "application/json")
            .answer_status()
            .send(&json!({"expected_revision":revision,"annotations":annotations}).to_string())
            .unwrap_or_else(|error| panic!("markup transport failed: {error}"));
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(Box::new(response))
        }
    };
    let successful_body = |response: crate::Reply| {
        assert_eq!(response.status(), 200);
        let body: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
        assert_eq!(body["store"], CONNECTION);
        assert_eq!(body["qualified_id"], format!("{CONNECTION}:SYNTH-42"));
        body
    };
    let conflict = |response: Box<crate::Reply>| {
        let status = response.status();
        let body = crate::json_body(*response);
        assert_eq!(status, 409, "expected a conflict, got {body}");
        assert!(body.get("code").is_none(), "markup is not a stale ticket");
        body["error"].as_str().unwrap().to_owned()
    };
    let label = annotation("callout");
    assert!(
        conflict(put(routes, "51", "stale", &[label.clone(), label.clone()]).unwrap_err())
            .ends_with(hotsheet_model::INVALID_MEDIA_ANNOTATIONS)
    );

    let malformed = routes.replace("SYNTH-42", "malformed%20key");
    assert_eq!(
        conflict(put(&malformed, "51", "stale", &[]).unwrap_err()),
        "invalid native id 'malformed key' for the jira provider"
    );
    for id in ["52", "999"] {
        assert_eq!(
            conflict(put(routes, id, "stale", &[]).unwrap_err()),
            format!("ticket '{id}' was not found in provider connection '{CONNECTION}'")
        );
    }

    let refreshed = successful_body(put(routes, "51", "stale", &[]).unwrap());
    let original = refreshed["attachments"][0]["revision"].as_str().unwrap();
    let updated =
        successful_body(put(routes, "51", original, std::slice::from_ref(&label)).unwrap());
    let attachment = &updated["attachments"][0];
    assert_eq!(attachment["id"], "51");
    assert_eq!(attachment["annotations"], json!([label]));
    let new = attachment["revision"].as_str().unwrap();
    assert_ne!(new, original);

    let retry = successful_body(put(routes, "51", original, std::slice::from_ref(&label)).unwrap());
    assert_eq!(&retry["attachments"][0], attachment);
    assert_eq!(
        conflict(put(routes, "51", original, &[]).unwrap_err()),
        format!(
            "provider conflict for '{CONNECTION}:SYNTH-42': attachment changed since this gallery session opened"
        )
    );
    assert_eq!(
        conflict(put(routes, "51", new, &[annotation("edited")]).unwrap_err()),
        format!(
            "provider conflict for '{CONNECTION}:SYNTH-42': attachment changed during crop upload"
        )
    );
}

fn serve_markup(listener: &TcpListener, auth: (&str, &str)) {
    let files = json!([
        {"id":"51","filename":"proof.png","created":"2026-01-01T00:00:00Z"},
        {"id":"52","filename":"hotsheet-51-crop-synthetic.png","created":"2026-01-01T00:00:01Z"}
    ]);
    let issue = attachment_issue(&files);
    let snapshot = |record: Option<&Value>| {
        json!({
            "fields":{"attachment":files},
            "properties":record.map_or_else(|| json!({}), |record| json!({"hotsheet.attachment.51":record}))
        })
        .to_string()
    };
    let before = snapshot(None);
    let record = json!({"annotations":[annotation("callout")]});
    let after = snapshot(Some(&record));
    let external_change = json!({"annotations":[annotation("another-editor")]});
    let comments = format!("{ISSUE}/comment");
    let detail = |body: &str| {
        serve_read(listener, ISSUE, &issue, auth);
        serve_read(listener, &comments, r#"{"total":0,"comments":[]}"#, auth);
        serve_read(listener, ISSUE, body, auth);
    };

    // Hidden and missing requests each read once and stop. An unchanged
    // request with a stale revision refreshes only the ticket detail.
    for _ in 0..3 {
        serve_read(listener, ISSUE, &before, auth);
    }
    detail(&before);

    // A successful edit rechecks the snapshot, writes only the target
    // property, and returns a new revision from its committed projection.
    serve_read(listener, ISSUE, &before, auth);
    serve_read(listener, ISSUE, &before, auth);
    let (mut stream, _) = listener.accept().unwrap();
    let write = read_synthetic_request(&stream, auth).unwrap();
    assert_eq!(write.method, "PUT");
    assert_eq!(
        write.path,
        format!("{ISSUE}/properties/hotsheet.attachment.51")
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&write.body).unwrap(),
        record
    );
    respond(&mut stream, "{}");
    drop(stream);
    detail(&after);

    // The stale retry with identical markup returns existing state. An
    // actual stale edit and an interleaved update both stop before a write.
    serve_read(listener, ISSUE, &after, auth);
    detail(&after);
    serve_read(listener, ISSUE, &after, auth);
    serve_read(listener, ISSUE, &after, auth);
    serve_read(listener, ISSUE, &snapshot(Some(&external_change)), auth);
}
