use super::*;
use crate::http_failure::response_message;

const ALL: [Priority; 5] = [
    Priority::Lowest,
    Priority::Low,
    Priority::Default,
    Priority::High,
    Priority::Highest,
];

#[test]
fn hs2_nfva5r_github_priority_vocabulary_is_pinned() {
    let p = ProviderHttpPolicy::GitHub;
    for (word, priority) in [
        ("lowest", Priority::Lowest),
        ("low", Priority::Low),
        ("default", Priority::Default),
        ("normal", Priority::Default),
        ("medium", Priority::Default),
        ("high", Priority::High),
        ("highest", Priority::Highest),
        ("critical", Priority::Highest),
        ("urgent", Priority::Highest),
    ] {
        assert_eq!(parse_priority(p, word), Some(priority), "{word}");
    }
    for word in ["Low", "HIGH", "Medium", "", "p1", " low"] {
        assert_eq!(parse_priority(p, word), None, "{word}");
    }
    let names: Vec<_> = ALL.iter().map(|&value| priority_name(p, value)).collect();
    assert_eq!(names, ["lowest", "low", "default", "high", "highest"]);
}

#[test]
fn hs2_nfva5r_gitlab_priority_vocabulary_is_pinned() {
    let p = ProviderHttpPolicy::GitLab;
    for (word, priority) in [
        ("lowest", Priority::Lowest),
        ("low", Priority::Low),
        ("default", Priority::Default),
        ("medium", Priority::Default),
        ("high", Priority::High),
        ("highest", Priority::Highest),
        ("critical", Priority::Highest),
    ] {
        assert_eq!(parse_priority(p, word), Some(priority), "{word}");
    }
    // GitLab never accepted GitHub's extra aliases or other casing.
    for word in ["normal", "urgent", "Low", "HIGHEST", ""] {
        assert_eq!(parse_priority(p, word), None, "{word}");
    }
    let names: Vec<_> = ALL.iter().map(|&value| priority_name(p, value)).collect();
    assert_eq!(names, ["lowest", "low", "default", "high", "highest"]);
}

#[test]
fn hs2_nfva5r_jira_priority_vocabulary_is_pinned() {
    let p = ProviderHttpPolicy::Jira;
    for (word, priority) in [
        ("Lowest", Priority::Lowest),
        ("lowest", Priority::Lowest),
        ("LOW", Priority::Low),
        ("Medium", Priority::Default),
        ("medium", Priority::Default),
        ("High", Priority::High),
        ("hIgHeSt", Priority::Highest),
    ] {
        assert_eq!(parse_priority(p, word), Some(priority), "{word}");
    }
    // Jira's scheme has no `default`, `normal`, `critical` or `urgent`.
    for word in ["default", "normal", "critical", "urgent", "Blocker", ""] {
        assert_eq!(parse_priority(p, word), None, "{word}");
    }
    let names: Vec<_> = ALL.iter().map(|&value| priority_name(p, value)).collect();
    assert_eq!(names, ["Lowest", "Low", "Medium", "High", "Highest"]);
}

#[test]
fn hs2_nfva5r_every_priority_name_round_trips() {
    for provider in [
        ProviderHttpPolicy::GitHub,
        ProviderHttpPolicy::GitLab,
        ProviderHttpPolicy::Jira,
    ] {
        for priority in ALL {
            assert_eq!(
                parse_priority(provider, priority_name(provider, priority)),
                Some(priority),
                "{provider:?} {priority:?}"
            );
        }
    }
}

#[test]
fn hs2_nfva5r_transfer_marker_reads_strips_and_carries_the_trailer() {
    let body = "Details\n\nline two\n\n<!-- hotsheet-transfer {\"operation\":\"op-1\",\"source\":\"github:1\",\"n\":3} -->";
    assert_eq!(transfer_marker(body, "operation").as_deref(), Some("op-1"));
    assert_eq!(transfer_marker(body, "source").as_deref(), Some("github:1"));
    // Missing and non-string fields read as absent.
    assert_eq!(transfer_marker(body, "missing"), None);
    assert_eq!(transfer_marker(body, "n"), None);
    assert_eq!(strip_transfer_markers(body), "Details\n\nline two");
    let suffix = transfer_suffix(body).expect("suffix");
    assert_eq!(
        suffix,
        "\n\n<!-- hotsheet-transfer {\"operation\":\"op-1\",\"source\":\"github:1\",\"n\":3} -->"
    );
    // Carrying the suffix onto edited details reproduces a readable marker.
    let edited = format!("New details{suffix}");
    assert_eq!(
        transfer_marker(&edited, "operation").as_deref(),
        Some("op-1")
    );
    assert_eq!(strip_transfer_markers(&edited), "New details");
}

#[test]
fn hs2_nfva5r_transfer_helpers_ignore_bodies_without_a_trailer() {
    for body in ["", "plain", "<!-- hotsheet-transfer not json -->"] {
        assert_eq!(transfer_marker(body, "operation"), None, "{body:?}");
        assert_eq!(transfer_suffix(body), None, "{body:?}");
        assert_eq!(strip_transfer_markers(body), body);
    }
    // An inline marker without the separating blank line is read but never stripped.
    let inline = "text <!-- hotsheet-transfer {\"operation\":\"x\"} -->";
    assert_eq!(transfer_marker(inline, "operation").as_deref(), Some("x"));
    assert_eq!(transfer_suffix(inline), None);
    assert_eq!(strip_transfer_markers(inline), inline);
}

#[test]
fn hs2_nfva5r_parse_json_names_the_provider_and_connection() {
    let value: Value = parse_json(ProviderHttpPolicy::GitLab, "conn", "{\"a\":1}").unwrap();
    assert_eq!(value["a"], 1);
    for (provider, label) in [
        (ProviderHttpPolicy::GitHub, "GitHub"),
        (ProviderHttpPolicy::GitLab, "GitLab"),
        (ProviderHttpPolicy::Jira, "Jira"),
    ] {
        match parse_json::<Value>(provider, "conn-1", "not json") {
            Err(ProviderError::Conflict { ticket, message }) => {
                assert_eq!(ticket, "conn-1");
                assert!(
                    message.starts_with(&format!("invalid {label} response: ")),
                    "{message}"
                );
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

/// The hand-rolled encoder Jira used before HS2-NFVA5R, kept to prove byte equality.
fn previous_jira_base64(value: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in value.as_bytes().chunks(3) {
        let n = ((chunk[0] as u32) << 16)
            | ((chunk.get(1).copied().unwrap_or(0) as u32) << 8)
            | (chunk.get(2).copied().unwrap_or(0) as u32);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[test]
fn hs2_nfva5r_basic_credentials_use_standard_padded_base64() {
    assert_eq!(basic_credentials("a", "b"), "YTpi");
    assert_eq!(basic_credentials("ab", "c"), "YWI6Yw==");
    assert_eq!(basic_credentials("ab", "cd"), "YWI6Y2Q=");
    assert_eq!(basic_credentials("", ""), "Og==");
    for (user, token) in [
        ("user@example.test", "token-123"),
        ("u", "x".repeat(97).as_str()),
        ("ünïcode@example.test", "tök€n/+?"),
    ] {
        assert_eq!(
            basic_credentials(user, token),
            previous_jira_base64(&format!("{user}:{token}")),
            "{user}"
        );
    }
}

#[test]
fn hs2_nfva5r_provider_messages_share_one_extractor() {
    assert_eq!(
        response_message(
            ProviderHttpPolicy::GitHub,
            r#"{"message":"Bad credentials"}"#
        ),
        "Bad credentials"
    );
    assert_eq!(
        response_message(
            ProviderHttpPolicy::Jira,
            r#"{"errorMessages":["No issue"]}"#
        ),
        "No issue"
    );
    assert_eq!(
        response_message(ProviderHttpPolicy::GitHub, "plain"),
        "plain"
    );
    assert_eq!(
        response_message(ProviderHttpPolicy::Jira, r#"{"message":"x"}"#),
        r#"{"message":"x"}"#
    );
}
