use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MachinePathPolicy {
    pattern: String,
    home_previous_character: String,
    allowed_home_names: BTreeMap<String, String>,
    allowed_volume_names: BTreeMap<String, String>,
}

static MACHINE_PATHS: LazyLock<(MachinePathPolicy, Regex, Regex)> = LazyLock::new(|| {
    let policy: MachinePathPolicy = serde_json::from_str(include_str!(
        "../../../../guidance/machine-path-policy.json"
    ))
    .expect("checked-in guidance machine-path policy");
    let paths = Regex::new(&policy.pattern).expect("guidance path expression");
    let home_boundary =
        Regex::new(&policy.home_previous_character).expect("guidance home boundary");
    (policy, paths, home_boundary)
});

pub(super) fn machine_path(text: &str) -> bool {
    let (policy, paths, home_boundary) = &*MACHINE_PATHS;
    let mut offset = 0;
    while let Some(found) = paths.captures_at(text, offset) {
        let span = found.get(0).expect("whole match");
        // Rust regex has no lookbehind. Match the same boundary as the JS instruction
        // policy and resume inside an excluded hit so it cannot hide a later match.
        if span.as_str().starts_with("/home/")
            && text[..span.start()]
                .chars()
                .next_back()
                .is_some_and(|previous| home_boundary.is_match(previous.encode_utf8(&mut [0; 4])))
        {
            offset = span.start() + 1;
            continue;
        }
        offset = span.end();
        let (raw, allowed) = match found.get(3) {
            Some(volume) => (volume.as_str(), &policy.allowed_volume_names),
            None => (
                found
                    .get(1)
                    .or_else(|| found.get(2))
                    .expect("home")
                    .as_str(),
                &policy.allowed_home_names,
            ),
        };
        let name = if raw == "..." {
            raw
        } else {
            raw.trim_end_matches('.')
        };
        if !allowed.contains_key(name) {
            return true;
        }
    }
    false
}

static KNOWN_CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?m)-----BEGIN (?:[A-Z0-9]+ )?PRIVATE KEY-----",
        r"|\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{25,})\b",
        r"|\b(?:xox[baprs]-[A-Za-z0-9-]{15,}|(?:AKIA|ASIA)[A-Z0-9]{16})\b",
        r"|(?i)https?://[^\s/:@]+:[^\s/@]+@",
    ))
    .expect("guidance credential expression")
});

static LABELED_CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?im)(?:^|[^A-Za-z0-9_.-])["']?"#,
        r#"(?:[A-Za-z0-9]+[_-])*(?:api[_-]?key|token|secret|password|passwd|authorization)["']?"#,
        r#"[ \t]*[:=][ \t]*(?:"([^"\r\n]*)"|'([^'\r\n]*)'|((?:Bearer[ \t]+)?[^\s,;{}\[\]]+))"#,
    ))
    .expect("guidance labeled credential expression")
});

fn credential_placeholder(value: &str) -> bool {
    value.is_empty()
        || value.eq_ignore_ascii_case("null")
        || value.eq_ignore_ascii_case("none")
        || value.eq_ignore_ascii_case("false")
        || value.eq_ignore_ascii_case("true")
        || value.eq_ignore_ascii_case("placeholder")
        || value.eq_ignore_ascii_case("redacted")
        || value == "..."
        || (value.len() > 2
            && value.starts_with('`')
            && value.ends_with('`')
            && value[1..value.len() - 1]
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'))
        || value.starts_with('$')
        || value.starts_with("process.env.")
        || value.starts_with("YOUR_")
        || (value.starts_with('<') && value.ends_with('>'))
        || value.bytes().all(|byte| byte == b'*')
}

pub(super) fn credential(text: &str) -> bool {
    if KNOWN_CREDENTIAL.is_match(text) {
        return true;
    }
    LABELED_CREDENTIAL.captures_iter(text).any(|found| {
        let value = found
            .get(1)
            .or_else(|| found.get(2))
            .or_else(|| found.get(3))
            .expect("credential value")
            .as_str()
            .trim();
        let value = value
            .get(..7)
            .filter(|prefix| prefix.eq_ignore_ascii_case("bearer "))
            .map_or(value, |_| value[7..].trim());
        !credential_placeholder(value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_z752e8_shared_machine_path_policy() {
        let account = ["S", "yntheticAuthorFixture"].concat();
        let volume = ["Fixture", "Disk"].concat();
        for value in [
            format!("/Users/{account}/repo"),
            format!("file:///home/{account}/repo"),
            format!(r"D:\Users\{account}\repo"),
            format!(r"D:\\Users\\{account}\repo"),
            format!("D:/Users/{account}/repo"),
            format!("ai-cache/-Users-{account}-Projects"),
            format!("/Volumes/{volume}/repo"),
            format!("per-user/home/-Users-{account}-Projects"),
        ] {
            assert!(machine_path(&value));
        }
        assert!(!machine_path("/Users/synthetic/src /Volumes/Scratch."));
        assert!(!machine_path(&format!("per-user/home/{account}")));
    }

    #[test]
    fn hs2_z752e8_detects_literal_credentials_without_matching_references() {
        let fake_value = ["only", "Synthetic", "Fixture", "493"].concat();
        for value in [
            format!(r#"{{"APP_API_KEY": "{fake_value}"}}"#),
            format!("my_auth_token='{fake_value}'"),
            format!("authorization: Bearer {fake_value}"),
            format!("https://synthetic:{fake_value}@example.invalid"),
            ["-----BEGIN ", "TEST PRIVATE KEY-----"].concat(),
            ["gh", "p_", &"SYNTHETIC".repeat(5)].concat(),
        ] {
            assert!(credential(&value));
        }
        for value in [
            r#"{"TOKEN":"${API_KEY}","SECRET":"<SECRET>"}"#,
            "api_key=YOUR_API_KEY",
            "authorization: Bearer <token>",
            r#"Authorization="Bearer ${TOKEN}""#,
            "password: `HOTSHEET_PASSWORD`",
            "Use an API token from the configured secret store.",
            "-----BEGIN CERTIFICATE-----",
        ] {
            assert!(!credential(value));
        }
    }
}
