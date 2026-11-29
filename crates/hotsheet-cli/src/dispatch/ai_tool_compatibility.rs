//! Opt-in local version evidence for the bundled AI tool integrations (HS2-PMWY37).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use hotsheet_aitools::{launch_safety::resolve_program, probe};
use hotsheet_plugins::Plugin;
use semver::Version;
use serde::Serialize;

#[derive(Serialize)]
struct LaunchEvidence {
    tool: &'static str,
    version: &'static str,
    verified_on: &'static str,
    observed: &'static str,
    reference: &'static str,
}

// Each entry records one real version and what the verification actually exercised. A
// successful check at one version does not confer launch evidence on adjacent versions.
const LAUNCH_EVIDENCE: &[LaunchEvidence] = &[LaunchEvidence {
    tool: "opencode",
    version: "2.4.1",
    verified_on: "2026-11-24",
    observed: "interactive terminal attachment, selected model, private server shutdown",
    reference: "HS2-W42KWS",
}];

#[derive(Serialize)]
struct ToolReport<'a> {
    tool: &'a str,
    launch: Option<LaunchDeclaration<'a>>,
    drive: Option<DriveDeclaration<'a>>,
    session_push: Option<SessionPushDeclaration<'a>>,
    setup: SetupDeclaration<'a>,
    executables: Vec<ExecutableObservation<'a>>,
    launch_evidence: Option<&'static LaunchEvidence>,
    launch_status: LaunchStatus,
    next_action: Option<&'static str>,
}

#[derive(Serialize)]
struct LaunchDeclaration<'a> {
    program: &'a str,
    args: &'a [String],
    model_args: &'a [String],
    effort_args: &'a [String],
    prompt_args: &'a [String],
}

#[derive(Serialize)]
struct DriveDeclaration<'a> {
    program: &'a str,
    transport: &'a str,
    args: &'a [String],
    model_flag: Option<&'a str>,
    effort_flag: Option<&'a str>,
    model_catalog_args: &'a [String],
    session_options: &'a [String],
}

#[derive(Serialize)]
struct SessionPushDeclaration<'a> {
    mechanism: &'a str,
    port_args: &'a [String],
}

#[derive(Serialize)]
struct SetupDeclaration<'a> {
    targets: Vec<&'a str>,
    mcp_program: &'a str,
    mcp_args: &'a [String],
}

#[derive(Serialize)]
struct ExecutableObservation<'a> {
    program: &'a str,
    path: Option<PathBuf>,
    #[serde(flatten)]
    version: VersionObservation,
}

#[derive(Serialize)]
#[serde(tag = "probe", rename_all = "snake_case")]
enum VersionObservation {
    Observed { version: String },
    Missing,
    Failed { exit_code: Option<i32> },
    Unrecognized,
    Unavailable,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum LaunchStatus {
    NotDeclared,
    VersionUnavailable,
    NoEvidence,
    PreviouslyVerified,
    NewerThanVerified,
    OlderThanVerified,
}

pub(super) fn report(json: bool) -> Result<()> {
    let plugins = hotsheet_plugins::builtin_plugins();
    let reports: Vec<_> = plugins.iter().map(inspect).collect();
    let output = if json {
        serde_json::to_string(&reports)?
    } else {
        serde_json::to_string_pretty(&reports)?
    };
    println!("{output}");
    Ok(())
}

fn inspect(plugin: &Plugin) -> ToolReport<'_> {
    let manifest = &plugin.manifest;
    let launch = manifest.launch.as_ref();
    let drive = manifest.drive.as_ref();
    let launch_program = launch.map(|spec| spec.program.as_str());
    let distinct_drive_program = drive
        .map(|spec| spec.program.as_str())
        .filter(|program| Some(*program) != launch_program);
    let executables: Vec<_> = launch_program
        .into_iter()
        .chain(distinct_drive_program)
        .map(observe)
        .collect();
    let launch_evidence = LAUNCH_EVIDENCE
        .iter()
        .find(|entry| entry.tool == plugin.id());
    let launch_status = match launch_program {
        Some(_) => compare(&executables[0].version, launch_evidence),
        None => LaunchStatus::NotDeclared,
    };
    let next_action = match launch_status {
        LaunchStatus::NewerThanVerified
        | LaunchStatus::OlderThanVerified
        | LaunchStatus::NoEvidence => Some(
            "Verify launch and declared capabilities in an isolated test account before relying on this version.",
        ),
        LaunchStatus::VersionUnavailable => {
            Some("Check the installed CLI on Hot Sheet PATH and retry.")
        }
        LaunchStatus::NotDeclared | LaunchStatus::PreviouslyVerified => None,
    };
    ToolReport {
        tool: plugin.id(),
        launch: launch.map(|spec| LaunchDeclaration {
            program: &spec.program,
            args: &spec.args,
            model_args: &spec.model_args,
            effort_args: &spec.effort_args,
            prompt_args: &spec.prompt_args,
        }),
        drive: drive.map(|spec| DriveDeclaration {
            program: &spec.program,
            transport: &spec.transport,
            args: &spec.args,
            model_flag: spec.model_flag.as_deref(),
            effort_flag: spec.effort_flag.as_deref(),
            model_catalog_args: &spec.model_catalog_args,
            session_options: &spec.session_options,
        }),
        session_push: manifest
            .session_push
            .as_ref()
            .map(|spec| SessionPushDeclaration {
                mechanism: &spec.mechanism,
                port_args: &spec.port_args,
            }),
        setup: SetupDeclaration {
            targets: plugin.target_paths(),
            mcp_program: &manifest.mcp.command,
            mcp_args: &manifest.mcp.args,
        },
        executables,
        launch_evidence,
        launch_status,
        next_action,
    }
}

fn observe(program: &str) -> ExecutableObservation<'_> {
    let Ok(path) = resolve_program(program) else {
        return ExecutableObservation {
            program,
            path: None,
            version: VersionObservation::Missing,
        };
    };
    let version = read_version(&path).unwrap_or(VersionObservation::Unavailable);
    ExecutableObservation {
        program,
        path: Some(path),
        version,
    }
}

fn read_version(path: &Path) -> Result<VersionObservation> {
    // Resolve before changing the child's working directory, including when PATH used a
    // relative entry. Preserve the resolved path in the report as seen by terminal launch.
    let executable = std::path::absolute(path).context("resolving the probe executable")?;
    let workspace =
        probe::probe_workspace().context("creating an isolated version probe workspace")?;
    let home = workspace.path().join("home");
    std::fs::create_dir(&home).context("creating an isolated probe home")?;
    let mut command = hotsheet_ticketing::git::launch_resolved(executable, None, None);
    isolate_command(&mut command, workspace.path(), &home);
    let output = probe::run_probe(command.arg("--version")).map_err(anyhow::Error::msg)?;
    if !output.status.success() {
        return Ok(VersionObservation::Failed {
            exit_code: output.status.code(),
        });
    }
    let version = parse_version(&output.stdout).or_else(|| parse_version(&output.stderr));
    Ok(match version {
        Some(version) => VersionObservation::Observed {
            version: version.to_string(),
        },
        None => VersionObservation::Unrecognized,
    })
}

fn isolate_command(command: &mut Command, directory: &Path, home: &Path) {
    command
        .current_dir(directory)
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home)
        .env("LOCALAPPDATA", home)
        .env("CODEX_HOME", home.join(".codex"))
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("TMPDIR", directory)
        .env("TMP", directory)
        .env("TEMP", directory)
        .env("HOTSHEET_NATIVE_SECRETS", "deny");
    // Keep runtime lookup usable for installed executables implemented as script wrappers.
    for name in ["PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
}

fn parse_version(output: &[u8]) -> Option<Version> {
    String::from_utf8_lossy(&output[..output.len().min(1024)])
        .lines()
        .take(3)
        .flat_map(str::split_whitespace)
        .find_map(|word| Version::parse(word.strip_prefix('v').unwrap_or(word)).ok())
}

fn compare(version: &VersionObservation, evidence: Option<&LaunchEvidence>) -> LaunchStatus {
    let VersionObservation::Observed { version } = version else {
        return LaunchStatus::VersionUnavailable;
    };
    let Some(verified) = evidence else {
        return LaunchStatus::NoEvidence;
    };
    use std::cmp::Ordering;
    let observed = Version::parse(version).expect("observations are parsed semantic versions");
    let verified = Version::parse(verified.version).expect("reviewed launch evidence is versioned");
    match observed.cmp_precedence(&verified) {
        Ordering::Less => LaunchStatus::OlderThanVerified,
        Ordering::Equal if observed == verified => LaunchStatus::PreviouslyVerified,
        Ordering::Equal => LaunchStatus::NoEvidence,
        Ordering::Greater => LaunchStatus::NewerThanVerified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_pmwy37_extracts_only_the_version_and_compares_verified_releases() {
        let evidence = LAUNCH_EVIDENCE.first();
        for (output, expected) in [
            ("opencode v2.4.1", LaunchStatus::PreviouslyVerified),
            ("opencode 2.10.0", LaunchStatus::NewerThanVerified),
            ("opencode 2.4.1+patched", LaunchStatus::NoEvidence),
            ("opencode 2.4.1-alpha.1", LaunchStatus::OlderThanVerified),
            ("opencode 1.17.18", LaunchStatus::OlderThanVerified),
        ] {
            let version = parse_version(output.as_bytes()).unwrap().to_string();
            assert_eq!(
                compare(&VersionObservation::Observed { version }, evidence),
                expected
            );
        }
        assert_eq!(parse_version(b"no bounded semantic version"), None);
        assert_eq!(
            parse_version(b"v2.4.1 (tool account details)")
                .unwrap()
                .to_string(),
            "2.4.1"
        );
        assert_eq!(
            compare(&VersionObservation::Unrecognized, evidence),
            LaunchStatus::VersionUnavailable
        );
    }
}
