//! Declared-flag acceptance for the local AI CLI compatibility inventory (HS2-4PJNHM).
//!
//! A bundled plugin manifest names the flags and subcommands Hot Sheet passes to each tool
//! when it launches a terminal, selects a model or effort, drives a headless turn, resumes a
//! conversation, opens a session-push port, reads a model catalog, or checks sign-in. This
//! module turns those declarations into capability rows and classifies each against the
//! installed CLI's own help text. Only the manifest's flag names leave the check: raw help
//! is matched here and then discarded by the caller.

use serde::Serialize;

use hotsheet_plugins::Manifest;

/// One declared capability and the CLI words it depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DeclaredCapability {
    pub(super) capability: &'static str,
    pub(super) program: String,
    /// A subcommand the words belong to (`codex app-server`, `opencode acp`), if any.
    pub(super) subcommand: Option<String>,
    /// Flags that must appear in the help of `program [subcommand]`.
    pub(super) flags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FlagStatus {
    /// Every word appears in the installed help, none marked deprecated.
    Documented,
    /// Every word appears, but at least one is described as deprecated.
    Deprecated,
    /// At least one word is absent from the installed help.
    Undocumented,
    /// The help command failed, timed out, or printed nothing.
    HelpUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct CapabilityObservation {
    pub(super) capability: &'static str,
    pub(super) program: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) subcommand: Option<String>,
    pub(super) flags: Vec<String>,
    pub(super) status: FlagStatus,
    /// The declared words the help omits (undocumented) or calls deprecated.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) flagged: Vec<String>,
}

/// Every capability the manifest declares that depends on CLI words, in report order.
pub(super) fn declared_capabilities(manifest: &Manifest) -> Vec<DeclaredCapability> {
    let mut out = Vec::new();
    let mut push = |capability, program: &str, words: &[String]| {
        let (subcommand, flags) = split_words(words);
        if subcommand.is_some() || !flags.is_empty() {
            out.push(DeclaredCapability {
                capability,
                program: program.to_string(),
                subcommand,
                flags,
            });
        }
    };
    if let Some(launch) = &manifest.launch {
        push("launch", &launch.program, &launch.args);
        push("launch_model", &launch.program, &launch.model_args);
        push("launch_effort", &launch.program, &launch.effort_args);
        push("launch_prompt", &launch.program, &launch.prompt_args);
    }
    if let Some(drive) = &manifest.drive {
        let (subcommand, _) = split_words(&drive.args);
        let program = drive.program.as_str();
        push("drive", program, &drive.args);
        // Per-turn flags go to the same command line as the drive arguments.
        let mut per_turn = |capability, flags: Vec<String>| {
            if !flags.is_empty() {
                let words: Vec<String> = subcommand.iter().cloned().chain(flags).collect();
                push(capability, program, &words);
            }
        };
        per_turn(
            "drive_model",
            [&drive.model_flag, &drive.effort_flag]
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
        );
        per_turn("drive_resume", drive.resume_flag.iter().cloned().collect());
        push("model_catalog", program, &drive.model_catalog_args);
        push("usage_query", program, &drive.usage_query_args);
        push("auth_status", program, &drive.auth_status_args);
    }
    if let (Some(push_spec), Some(launch)) = (&manifest.session_push, &manifest.launch) {
        push("session_push", &launch.program, &push_spec.port_args);
    }
    out
}

/// The leading subcommand (a first word that is not a flag) and every flag word. Values
/// and placeholders (`stream-json`, `{model}`, `/usage`) are not checked.
fn split_words(words: &[String]) -> (Option<String>, Vec<String>) {
    let subcommand = words
        .first()
        .filter(|word| !word.starts_with('-') && !word.contains('{'))
        .cloned();
    let mut flags: Vec<String> = Vec::new();
    for word in words {
        if let Some(flag) = flag_name(word)
            && !flags.iter().any(|seen| seen == flag)
        {
            flags.push(flag.to_string());
        }
    }
    (subcommand, flags)
}

/// `--config` from `--config` or `--config=value`; `None` for a value or a lone `-`.
fn flag_name(word: &str) -> Option<&str> {
    if !word.starts_with('-') || word.len() < 2 || word == "--" {
        return None;
    }
    let name = word.split('=').next().unwrap_or(word);
    let body = name.trim_start_matches('-');
    (!body.is_empty() && body.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .then_some(name)
}

/// Classify `capability` against the help of its program (`top_help`) and, when it names
/// a subcommand, that subcommand's help. `None` means the help was unavailable.
pub(super) fn classify(
    capability: &DeclaredCapability,
    top_help: Option<&str>,
    subcommand_help: Option<&str>,
) -> CapabilityObservation {
    let observation = |status, flagged| CapabilityObservation {
        capability: capability.capability,
        program: capability.program.clone(),
        subcommand: capability.subcommand.clone(),
        flags: capability.flags.clone(),
        status,
        flagged,
    };
    let Some(top) = top_help.filter(|text| !text.trim().is_empty()) else {
        return observation(FlagStatus::HelpUnavailable, Vec::new());
    };
    let mut missing = Vec::new();
    let mut deprecated = Vec::new();
    let flag_help = match &capability.subcommand {
        Some(subcommand) => {
            if find_word(top, subcommand).is_none() {
                missing.push(subcommand.clone());
            }
            if capability.flags.is_empty() {
                None
            } else {
                match subcommand_help.filter(|text| !text.trim().is_empty()) {
                    Some(help) => Some(help),
                    None => return observation(FlagStatus::HelpUnavailable, Vec::new()),
                }
            }
        }
        None => Some(top),
    };
    if let Some(help) = flag_help {
        for flag in &capability.flags {
            match find_word(help, flag) {
                None => missing.push(flag.clone()),
                Some(offset) if described_as_deprecated(help, offset) => {
                    deprecated.push(flag.clone())
                }
                Some(_) => {}
            }
        }
    }
    if !missing.is_empty() {
        observation(FlagStatus::Undocumented, missing)
    } else if !deprecated.is_empty() {
        observation(FlagStatus::Deprecated, deprecated)
    } else {
        observation(FlagStatus::Documented, Vec::new())
    }
}

/// The byte offset of `word` as a whole option or command name in `help`.
fn find_word(help: &str, word: &str) -> Option<usize> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let mut from = 0;
    while let Some(found) = help[from..].find(word) {
        let start = from + found;
        let end = start + word.len();
        let before = help[..start].chars().next_back();
        let after = help[end..].chars().next();
        if !before.is_some_and(is_name) && !after.is_some_and(is_name) {
            return Some(start);
        }
        from = end;
    }
    None
}

/// Whether the help line that documents the word at `offset`, or the description line
/// after it (clap's long help), calls it deprecated.
fn described_as_deprecated(help: &str, offset: usize) -> bool {
    let line_start = help[..offset].rfind('\n').map_or(0, |at| at + 1);
    help[line_start..]
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(2)
        .any(|line| line.to_ascii_lowercase().contains("deprecated"))
}

/// One actionable sentence for every capability whose declared words the installed CLI
/// does not document or calls deprecated, or `None` when every check passed.
pub(super) fn flag_next_action(
    tool: &str,
    version: Option<&str>,
    observations: &[CapabilityObservation],
) -> Option<String> {
    let installed = match version {
        Some(version) => format!("Installed {tool} {version}"),
        None => format!("Installed {tool}"),
    };
    let mut problems = Vec::new();
    for row in observations {
        let words = row.flagged.join(", ");
        match row.status {
            FlagStatus::Undocumented => problems.push(format!(
                "does not document {words} used by {}",
                row.capability
            )),
            FlagStatus::Deprecated => problems.push(format!(
                "marks {words} used by {} as deprecated",
                row.capability
            )),
            FlagStatus::HelpUnavailable => {
                problems.push(format!("gave no help to check {}", row.capability))
            }
            FlagStatus::Documented => {}
        }
    }
    (!problems.is_empty()).then(|| {
        format!(
            "{installed} {}. Update the plugin manifest's declared arguments or install a supported release, then verify the capability with scripts/ai-cli-matrix.mjs.",
            problems.join("; ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capability(subcommand: Option<&str>, flags: &[&str]) -> DeclaredCapability {
        DeclaredCapability {
            capability: "drive",
            program: "tool".into(),
            subcommand: subcommand.map(str::to_string),
            flags: flags.iter().map(|flag| flag.to_string()).collect(),
        }
    }

    #[test]
    fn hs2_4pjnhm_splits_subcommands_flags_and_values() {
        let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(
            split_words(&words(&[
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json"
            ])),
            (None, words(&["-p", "--input-format", "--output-format"]))
        );
        assert_eq!(
            split_words(&words(&["app-server"])),
            (Some("app-server".into()), vec![])
        );
        assert_eq!(
            split_words(&words(&["--config", "model_reasoning_effort=\"{effort}\""])),
            (None, words(&["--config"]))
        );
        assert_eq!(
            split_words(&words(&["{model}", "--port={port}", "-", "--"])),
            (None, words(&["--port"]))
        );
        assert_eq!(
            split_words(&words(&["-p", "/usage", "-p"])),
            (None, words(&["-p"]))
        );
    }

    #[test]
    fn hs2_4pjnhm_classifies_documented_deprecated_missing_and_unavailable_help() {
        let help = "Usage: tool [OPTIONS]\n\n  -m, --model <M>   Model\n  -c, --config <k=v>\n          Deprecated. Override a key.\n\n      --no-daemon\n          Run alone\n";
        let documented = classify(
            &capability(None, &["--model", "--no-daemon"]),
            Some(help),
            None,
        );
        assert_eq!(documented.status, FlagStatus::Documented);
        assert!(documented.flagged.is_empty());

        let deprecated = classify(&capability(None, &["--config"]), Some(help), None);
        assert_eq!(deprecated.status, FlagStatus::Deprecated);
        assert_eq!(deprecated.flagged, ["--config"]);

        // A prefix of another flag is not the flag; missing wins over deprecated.
        let missing = classify(
            &capability(None, &["--config", "--mod", "-i"]),
            Some(help),
            None,
        );
        assert_eq!(missing.status, FlagStatus::Undocumented);
        assert_eq!(missing.flagged, ["--mod", "-i"]);

        for empty in [None, Some(""), Some("  \n")] {
            assert_eq!(
                classify(&capability(None, &["--model"]), empty, None).status,
                FlagStatus::HelpUnavailable
            );
        }
    }

    #[test]
    fn hs2_4pjnhm_checks_a_subcommand_in_the_top_help_and_its_flags_in_its_own() {
        let top = "Commands:\n  app-server  Run the server\n  exec        Run once\n";
        let sub = "Usage: tool app-server [OPTIONS]\n      --listen <URL>\n";
        let ok = classify(&capability(Some("app-server"), &[]), Some(top), None);
        assert_eq!(ok.status, FlagStatus::Documented);
        let gone = classify(&capability(Some("acp"), &[]), Some(top), None);
        assert_eq!(
            (gone.status, gone.flagged),
            (FlagStatus::Undocumented, vec!["acp".to_string()])
        );
        let flags = classify(
            &capability(Some("app-server"), &["--listen", "--port"]),
            Some(top),
            Some(sub),
        );
        assert_eq!(flags.flagged, ["--port"]);
        assert_eq!(
            classify(
                &capability(Some("app-server"), &["--listen"]),
                Some(top),
                None
            )
            .status,
            FlagStatus::HelpUnavailable
        );
        // A name embedded in a longer word does not count.
        assert_eq!(
            classify(
                &capability(Some("exec"), &[]),
                Some("  exec-policy  x\n"),
                None
            )
            .status,
            FlagStatus::Undocumented
        );
    }

    #[test]
    fn hs2_4pjnhm_next_action_names_each_failing_capability_and_word() {
        let row = |capability, status, flagged: &[&str]| CapabilityObservation {
            capability,
            program: "codex".into(),
            subcommand: None,
            flags: vec![],
            status,
            flagged: flagged.iter().map(|w| w.to_string()).collect(),
        };
        assert_eq!(
            flag_next_action(
                "codex",
                Some("1.0.0"),
                &[row("launch", FlagStatus::Documented, &[])]
            ),
            None
        );
        let action = flag_next_action(
            "codex",
            Some("1.0.0"),
            &[
                row("launch", FlagStatus::Undocumented, &["--no-daemon"]),
                row("launch_effort", FlagStatus::Deprecated, &["--config"]),
                row("drive", FlagStatus::HelpUnavailable, &[]),
            ],
        )
        .unwrap();
        assert!(action.starts_with("Installed codex 1.0.0 does not document --no-daemon used by launch; marks --config used by launch_effort as deprecated; gave no help to check drive."), "{action}");
        assert!(
            flag_next_action(
                "agy",
                None,
                &[row("drive", FlagStatus::HelpUnavailable, &[])]
            )
            .unwrap()
            .starts_with("Installed agy gave no help")
        );
    }

    #[test]
    fn hs2_4pjnhm_bundled_manifests_declare_the_expected_capability_words() {
        let plugins = hotsheet_plugins::builtin_plugins();
        let rows = |id: &str| {
            let plugin = plugins.iter().find(|plugin| plugin.id() == id).unwrap();
            declared_capabilities(&plugin.manifest)
                .into_iter()
                .map(|row| (row.capability, row.subcommand, row.flags))
                .collect::<Vec<_>>()
        };
        let s = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let codex = rows("codex");
        assert!(
            codex.contains(&("launch", None, s(&["--no-daemon"]))),
            "{codex:?}"
        );
        assert!(codex.contains(&("launch_effort", None, s(&["--config"]))));
        assert!(codex.contains(&("drive", Some("app-server".into()), vec![])));
        let claude = rows("claude");
        assert!(claude.contains(&(
            "drive",
            None,
            s(&["-p", "--input-format", "--output-format"])
        )));
        assert!(claude.contains(&("launch_effort", None, s(&["--effort"]))));
        let agy = rows("antigravity");
        assert!(agy.contains(&("drive_resume", None, s(&["--conversation"]))));
        assert!(agy.contains(&("drive_model", None, s(&["--model", "--effort"]))));
        assert!(agy.contains(&("launch_prompt", None, s(&["-i"]))));
        let opencode = rows("opencode");
        assert!(opencode.contains(&("drive", Some("acp".into()), vec![])));
        assert!(opencode.contains(&("model_catalog", Some("models".into()), vec![])));
        assert!(opencode.contains(&("session_push", None, s(&["--port"]))));
    }
}
