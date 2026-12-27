//! HS2-K6GW4E: the usage and transcript readers through the packaged `ai-drive` plugin.
//!
//! Each case reads the shared synthetic fixtures (`tests/fixtures/usage`, see its README)
//! natively and through a real `hs-ai-drive` process over JSON-RPC and protobuf, and
//! compares the results field by field: the Claude transcript rows and their follower's
//! priced messages, the subagent listing, the Codex rollout signals and reader state, and
//! the Claude status-line reading. The recorded totals pin that the move changed no usage
//! number. The reads need no file watcher, so no case waits on file-system notifications.
//! Synthetic data only; no AI tool runs.

#[path = "../../test-support/stage_bin.rs"]
mod stage_bin;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::time::Duration;

use hotsheet_ai_drive::UsageReaders;
use hotsheet_ai_drive::claude_transcript_usage::{MessageUsage, TranscriptFollower};
use hotsheet_ai_drive::codex_rollout_watch::{RolloutReader, RolloutSignal, RolloutState};
use hotsheet_aitools::ai_drive_plugin::AiDriveRoute;
use hotsheet_plugin_host::{HostConfig, PluginStatus};
use hotsheet_plugin_protocol::Transport as Wire;
use hotsheet_ticketing::pricing::Prices;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const DRIVE: &str = "ai-drive";
const PARENT: &str = "00000000-0000-7000-8000-00000000a6f1";
const CHILD: &str = "00000000-0000-7000-8000-00000000a6c1";
const WIRES: [Wire; 2] = [Wire::Json, Wire::Protobuf];

struct World {
    _root: tempfile::TempDir,
    home: PathBuf,
    drives: PathBuf,
    /// A private copy of `tests/fixtures/usage`.
    fixtures: PathBuf,
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("fixture dir");
    for entry in std::fs::read_dir(from).expect("fixture listing") {
        let entry = entry.expect("fixture entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("fixture copy");
        }
    }
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temp dir");
        let path = hotsheet_sync::paths::canonicalize(root.path()).expect("canonical root");
        let world = Self {
            home: path.join("home"),
            drives: path.join("ai-drives"),
            fixtures: path.join("fixtures"),
            _root: root,
        };
        std::fs::create_dir_all(&world.home).expect("home");
        copy_tree(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/usage"),
            &world.fixtures,
        );
        let package = world.drives.join(DRIVE);
        std::fs::create_dir_all(package.join("bin")).expect("package dir");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled/ai-drive/manifest.toml"),
            package.join("manifest.toml"),
        )
        .expect("manifest");
        let exe = workspace_bin::path("hs-ai-drive");
        stage_bin::stage(
            &exe,
            &package.join("bin").join(exe.file_name().expect("exe")),
        )
        .expect("stage hs-ai-drive");
        world
    }

    fn approve(&self) {
        hotsheet_plugin_host::TrustStore::new(&self.home)
            .approve(DRIVE, &self.drives.join(DRIVE))
            .expect("approve");
    }

    fn route(&self, wire: Wire) -> AiDriveRoute {
        let mut config = HostConfig::new(self.home.clone(), "hotsheet-test", "0.0.0");
        config.transports = vec![wire];
        config.default_deadline = Duration::from_secs(20);
        config.shutdown_grace = Duration::from_secs(2);
        AiDriveRoute::owned(config, &self.drives).expect("packaged route")
    }

    /// Readers that must go through the plugin.
    fn plugin(&self, wire: Wire) -> (AiDriveRoute, UsageReaders) {
        let route = self.route(wire);
        let readers = UsageReaders::admitted(Some(&route));
        assert!(
            readers.uses_plugin(),
            "{wire:?}: the approved package reads"
        );
        (route, readers)
    }

    fn transcript(&self) -> PathBuf {
        self.fixtures
            .join("claude/projects/k6-project/k6-session.jsonl")
    }

    fn codex_home(&self) -> PathBuf {
        self.fixtures.join("codex")
    }

    fn rollout(&self, session: &str) -> PathBuf {
        hotsheet_ticketing::metrics::codex_work::find_rollout(&self.codex_home(), session)
            .expect("rollout search")
            .expect("fixture rollout")
    }

    fn prices(&self) -> Prices {
        serde_json::from_str(&std::fs::read_to_string(self.fixtures.join("prices.json")).unwrap())
            .expect("fixture prices")
    }
}

fn live_after() -> OffsetDateTime {
    OffsetDateTime::parse("2026-12-20T10:00:00Z", &Rfc3339).unwrap()
}

/// Every message a follower hands out once the turn ended, then whether it saw an
/// interrupt, and its resume offset.
fn follow_main(
    readers: &UsageReaders,
    path: &Path,
    prices: &Prices,
) -> (Vec<MessageUsage>, bool, u64) {
    let mut follower = TranscriptFollower::new(0);
    follower
        .read_appended_with(readers, path, Some(prices))
        .expect("read");
    let ready = follower.ready(true);
    let interrupted = follower.take_interrupt();
    follower.recorded(ready.len());
    (ready, interrupted, follower.resume_offset())
}

fn totals(messages: &[MessageUsage]) -> (u64, u64, u64, Option<f64>) {
    let mut cost = Some(0.0);
    let (mut tokens_in, mut tokens_out, mut cache) = (0, 0, 0);
    for message in messages {
        tokens_in += message.usage.tokens_in;
        tokens_out += message.usage.tokens_out;
        cache += message.usage.cache_read_in;
        cost = match (cost, message.usage.cost_usd) {
            (Some(sum), Some(amount)) => Some(sum + amount),
            _ => None,
        };
    }
    (tokens_in, tokens_out, cache, cost)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

#[test]
fn hs2_k6gw4e_claude_transcripts_read_the_same_through_the_plugin_on_both_wires() {
    let world = World::new();
    world.approve();
    let prices = world.prices();
    let native = UsageReaders::native();
    let transcript = world.transcript();
    let len = std::fs::metadata(&transcript).unwrap().len();
    let bytes = std::fs::read(&transcript).unwrap();
    // Every line boundary and a cursor inside each line.
    let mut cursors: Vec<u64> = vec![0];
    for (at, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            cursors.push(at as u64 + 1);
            cursors.push(at as u64 / 2 + 1);
        }
    }
    for wire in WIRES {
        let (route, plugin) = world.plugin(wire);
        for &cursor in &cursors {
            assert_eq!(
                plugin
                    .read_claude_transcript(&transcript, cursor, false)
                    .unwrap(),
                native
                    .read_claude_transcript(&transcript, cursor, false)
                    .unwrap(),
                "{wire:?} at {cursor}"
            );
        }
        // A cursor past the end restarts from the start, as a replaced transcript does.
        let restarted = plugin
            .read_claude_transcript(&transcript, len + 10, false)
            .unwrap();
        assert!(restarted.restarted);
        assert_eq!(
            restarted,
            native
                .read_claude_transcript(&transcript, len + 10, false)
                .unwrap()
        );
        // A transcript not created yet reads nothing; another error keeps its kind and text.
        let missing = world
            .fixtures
            .join("claude/projects/k6-project/absent.jsonl");
        assert_eq!(
            plugin.read_claude_transcript(&missing, 0, false).unwrap(),
            native.read_claude_transcript(&missing, 0, false).unwrap(),
        );
        let directory = world.fixtures.join("claude/projects/k6-project");
        let (via_plugin, in_process) = (
            plugin
                .read_claude_transcript(&directory, 0, false)
                .unwrap_err(),
            native
                .read_claude_transcript(&directory, 0, false)
                .unwrap_err(),
        );
        assert_eq!(
            (via_plugin.kind(), via_plugin.to_string()),
            (in_process.kind(), in_process.to_string())
        );

        // The follower's priced messages, interrupt and resume point.
        let followed = follow_main(&plugin, &transcript, &prices);
        assert_eq!(
            followed,
            follow_main(&native, &transcript, &prices),
            "{wire:?}"
        );
        let (messages, interrupted, resume) = followed;
        let ids: Vec<_> = messages.iter().map(|m| m.message_id.as_str()).collect();
        assert_eq!(ids, ["msg_k6_1", "msg_k6_2", "msg_k6_3"]);
        assert!(
            interrupted,
            "the newest main-chain user row is an interrupt"
        );
        assert_eq!(
            resume,
            bytes.iter().rposition(|b| *b == b'\n').unwrap() as u64 + 1,
            "the unterminated last line waits"
        );
        let (tokens_in, tokens_out, cache, cost) = totals(&messages[..2]);
        assert_eq!((tokens_in, tokens_out, cache), (145, 47, 100));
        assert!(close(cost.unwrap(), 0.000_915), "{cost:?}");
        assert_eq!(messages[2].usage.cost_usd, None, "an unpriced model");
        let (tokens_in, tokens_out, cache, _) = totals(&messages);
        assert_eq!(
            (tokens_in, tokens_out, cache),
            (152, 53, 104),
            "recorded main-chain totals"
        );
        assert!(messages[0].categories.is_some() && messages[1].categories.is_none());

        // Subagents: the listing and each sidechain follower.
        let listed = plugin.claude_subagent_transcripts(&transcript);
        assert_eq!(listed, native.claude_subagent_transcripts(&transcript));
        let agents: Vec<_> = listed.iter().map(|(agent, _)| agent.as_str()).collect();
        assert_eq!(agents, ["a1", "a2"], "an id that is not plain is skipped");
        let mut subagent_messages = Vec::new();
        for (_, path) in &listed {
            let ready = |readers: &UsageReaders| {
                let mut follower = TranscriptFollower::subagent(0);
                follower
                    .read_appended_with(readers, path, Some(&prices))
                    .unwrap();
                follower.ready(false)
            };
            let through = ready(&plugin);
            assert_eq!(through, ready(&native), "{wire:?} {path:?}");
            subagent_messages.extend(through);
        }
        let ids: Vec<_> = subagent_messages
            .iter()
            .map(|m| m.message_id.as_str())
            .collect();
        assert_eq!(ids, ["msg_a1_1", "msg_a2_1"], "a newest open message waits");
        let (tokens_in, tokens_out, cache, cost) = totals(&subagent_messages);
        assert_eq!((tokens_in, tokens_out, cache), (59, 13, 5));
        assert!(close(cost.unwrap(), 0.000_358_5), "{cost:?}");

        assert!(
            matches!(
                route.host().status(DRIVE),
                Some(PluginStatus::Running { .. })
            ),
            "{wire:?}: the plugin served the reads"
        );
    }
}

/// Feed `bytes` to a growing file in `steps`, reading after each with both readers.
fn grow_rollout(
    path: &Path,
    bytes: &[u8],
    steps: &[usize],
    session: &str,
    native: &UsageReaders,
    plugin: &UsageReaders,
) -> Vec<RolloutSignal> {
    std::fs::write(path, b"").unwrap();
    let mut through_native = RolloutReader::new(session, live_after());
    let mut through_plugin = RolloutReader::new(session, live_after());
    let mut all = Vec::new();
    let mut written = 0;
    for &step in steps.iter().chain(std::iter::once(&bytes.len())) {
        use std::io::Write as _;
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all(&bytes[written..step])
            .unwrap();
        written = step;
        let signals = through_plugin.read_appended_with(plugin, path).unwrap();
        assert_eq!(
            signals,
            through_native.read_appended_with(native, path).unwrap(),
            "after {step} bytes"
        );
        all.extend(signals);
    }
    all
}

#[test]
fn hs2_k6gw4e_codex_rollouts_read_the_same_through_the_plugin_on_both_wires() {
    let world = World::new();
    world.approve();
    let native = UsageReaders::native();
    let parent = world.rollout(PARENT);
    let child = world.rollout(CHILD);
    let bytes = std::fs::read(&parent).unwrap();
    for wire in WIRES {
        let (_route, plugin) = world.plugin(wire);
        let full = |readers: &UsageReaders, path: &Path, session: &str| {
            readers
                .read_codex_rollout(path, session, live_after(), 0, &RolloutState::default())
                .unwrap()
        };
        let read = full(&plugin, &parent, PARENT);
        assert_eq!(read, full(&native, &parent, PARENT), "{wire:?}");
        assert!(read.state.verified && read.state.structured_question_replies);
        assert_eq!(
            read.offset,
            bytes.iter().rposition(|b| *b == b'\n').unwrap() as u64 + 1,
            "the unterminated last record waits"
        );
        let kinds: Vec<&str> = read
            .signals
            .iter()
            .map(|signal| match signal {
                RolloutSignal::Halted { .. } => "halted",
                RolloutSignal::Resumed => "resumed",
                RolloutSignal::Usage(_) => "usage",
                RolloutSignal::Context(_) => "context",
                RolloutSignal::Question(_) => "question",
                RolloutSignal::UserInput => "user_input",
                RolloutSignal::Activity(_) => "activity",
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "resumed",
                "usage",
                "context",
                "activity",
                "question",
                "user_input",
                "usage",
                "activity",
                "resumed",
                "usage",
                "halted"
            ],
            "a rate-limits-only token count is no reading; earlier turns count nothing"
        );
        let usage: Vec<_> = read
            .signals
            .iter()
            .filter_map(|signal| match signal {
                RolloutSignal::Usage(usage) => Some(usage),
                _ => None,
            })
            .collect();
        let models: Vec<_> = usage.iter().map(|u| u.model.as_deref()).collect();
        assert_eq!(models, [Some("gpt-k6"), Some("gpt-k6"), None]);
        let sum = |f: fn(&&hotsheet_ai_drive::codex_rollout_watch::ResponseUsage) -> u64| {
            usage.iter().map(f).sum::<u64>()
        };
        assert_eq!(
            (
                sum(|u| u.tokens_in),
                sum(|u| u.tokens_out),
                sum(|u| u.cache_read_in)
            ),
            (180, 36, 20),
            "recorded parent totals"
        );
        assert_eq!(
            read.signals.last(),
            Some(&RolloutSignal::Halted {
                error_type: "usage_limit_exceeded".into(),
                message: "Synthetic usage limit reached.".into(),
            }),
            "the limit halt keeps its typed error"
        );

        // A child rollout is not the parent's; read as its own session it counts its
        // response (HS2-R3Y8Z7 follows it as a subagent).
        let foreign = full(&plugin, &child, PARENT);
        assert_eq!(foreign, full(&native, &child, PARENT));
        assert!(foreign.signals.is_empty() && !foreign.state.verified);
        let own = full(&plugin, &child, CHILD);
        assert_eq!(own, full(&native, &child, CHILD));
        assert!(matches!(
            own.signals.as_slice(),
            [RolloutSignal::Usage(usage)] if usage.model.as_deref() == Some("gpt-k6-mini")
                && (usage.tokens_in, usage.tokens_out, usage.cache_read_in) == (40, 4, 10)
        ));

        // Incremental reads at line boundaries and inside lines, then a replaced file.
        let growing = world.fixtures.join(format!("codex/growing-{wire:?}.jsonl"));
        let boundaries: Vec<usize> = bytes
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'\n')
            .flat_map(|(at, _)| [at / 2 + 1, at + 1])
            .collect();
        let mut steps = boundaries.clone();
        steps.sort_unstable();
        steps.dedup();
        let grown = grow_rollout(&growing, &bytes, &steps, PARENT, &native, &plugin);
        assert_eq!(grown, read.signals, "{wire:?}: growing equals one read");

        let mut through_native = RolloutReader::new(PARENT, live_after());
        let mut through_plugin = RolloutReader::new(PARENT, live_after());
        std::fs::write(&growing, &bytes).unwrap();
        assert_eq!(
            through_plugin
                .read_appended_with(&plugin, &growing)
                .unwrap(),
            through_native
                .read_appended_with(&native, &growing)
                .unwrap()
        );
        let first_line = bytes.iter().position(|b| *b == b'\n').unwrap() + 1;
        std::fs::write(&growing, &bytes[..first_line + 40]).unwrap();
        assert_eq!(
            through_plugin
                .read_appended_with(&plugin, &growing)
                .unwrap(),
            through_native
                .read_appended_with(&native, &growing)
                .unwrap(),
            "a replaced rollout is read again from its start"
        );

        // A missing rollout fails with the same kind and text.
        let gone = world.fixtures.join("codex/absent.jsonl");
        let (a, b) = (
            plugin
                .read_codex_rollout(&gone, PARENT, live_after(), 0, &RolloutState::default())
                .unwrap_err(),
            native
                .read_codex_rollout(&gone, PARENT, live_after(), 0, &RolloutState::default())
                .unwrap_err(),
        );
        assert_eq!((a.kind(), a.to_string()), (b.kind(), b.to_string()));
    }
}

/// HS2-R3Y8Z7: a session's subagent rollouts (a child, a 0.179-shaped child with its copy
/// of the parent's history, and a grandchild on the next day, beside a stranger's) are found
/// and read the same through the plugin on both wires, with the recorded child totals.
#[test]
fn hs2_r3y8z7_codex_subagent_rollouts_read_the_same_through_the_plugin_on_both_wires() {
    use hotsheet_ai_drive::codex_subagent_rollouts::{SubagentRollouts, ThreadLinkRead};
    const CHILD_2: &str = "00000000-0000-7000-8000-00000000a6c2";
    const GRANDCHILD: &str = "00000000-0000-7000-8000-00000000a6c3";
    const STRANGER: &str = "00000000-0000-7000-8000-00000000a6d1";
    let world = World::new();
    world.approve();
    let native = UsageReaders::native();
    let sessions = world.codex_home().join("sessions");
    let parent = world.rollout(PARENT);
    let mut paths: Vec<PathBuf> = [PARENT, CHILD, CHILD_2, GRANDCHILD, STRANGER]
        .iter()
        .map(|session| world.rollout(session))
        .collect();
    let partial = world.fixtures.join("codex/partial.jsonl");
    std::fs::write(&partial, br#"{"type":"session_meta""#).unwrap();
    paths.push(partial);
    paths.push(world.fixtures.join("codex/absent.jsonl"));
    let link = |thread: &str, parent: Option<&str>| ThreadLinkRead::Thread {
        thread_id: thread.into(),
        parent_thread_id: parent.map(str::to_owned),
    };
    let expected = [
        link(PARENT, None),
        link(CHILD, Some(PARENT)),
        link(CHILD_2, Some(PARENT)),
        link(GRANDCHILD, Some(CHILD_2)),
        link(STRANGER, Some("00000000-0000-7000-8000-00000000a6e1")),
        ThreadLinkRead::Pending,
        ThreadLinkRead::Pending,
    ];
    assert_eq!(native.read_codex_thread_links(&paths), expected);
    let follow = |readers: &UsageReaders| {
        let mut follow = SubagentRollouts::new(&sessions, PARENT, live_after());
        let usage = follow.read_usage(readers, &parent);
        let mut found: Vec<PathBuf> = follow.paths().map(Path::to_owned).collect();
        found.sort();
        let again = follow.read_usage(readers, &parent);
        (usage, found, again)
    };
    let (usage, found, again) = follow(&native);
    for wire in WIRES {
        let (route, plugin) = world.plugin(wire);
        // The package itself answers (a refusal would fall back in process unnoticed).
        let served = route
            .host()
            .call::<_, hotsheet_plugin_protocol::v1::AiDriveThreadLinks>(
                route.plugin_id(),
                hotsheet_plugin_protocol::ai_drive::method::READ_CODEX_THREAD_LINKS.name(),
                &hotsheet_plugin_protocol::v1::AiDriveThreadLinkRead {
                    paths: vec![paths[3].to_str().unwrap().to_owned()],
                },
                None,
            )
            .expect("the package serves thread links");
        assert_eq!(
            served.links[0].parent_thread_id.as_deref(),
            Some(CHILD_2),
            "{wire:?}"
        );
        assert_eq!(plugin.read_codex_thread_links(&paths), expected, "{wire:?}");
        assert_eq!(plugin.read_codex_thread_links(&[]), [], "{wire:?}");
        assert_eq!(
            follow(&plugin),
            (usage.clone(), found.clone(), again.clone()),
            "{wire:?}"
        );
    }
    assert_eq!(found, paths[1..4]);
    assert!(again.is_empty(), "each response is read once");
    let responses: Vec<_> = usage
        .iter()
        .map(|signal| match signal {
            RolloutSignal::Usage(usage) => usage,
            other => panic!("a subagent gives usage only, got {other:?}"),
        })
        .collect();
    let ids: Vec<_> = responses.iter().map(|u| u.response_id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "resp-k6-child-1",
            "resp-k6-child-2a",
            "resp-k6-child-2b",
            "resp-k6-grandchild-1"
        ],
        "the copied parent history and the stranger count nothing"
    );
    assert!(
        responses
            .iter()
            .all(|u| u.model.as_deref() == Some("gpt-k6-mini"))
    );
    let totals = responses.iter().fold((0, 0, 0), |(i, o, c), u| {
        (i + u.tokens_in, o + u.tokens_out, c + u.cache_read_in)
    });
    assert_eq!(totals, (88, 14, 17), "recorded subagent totals");
}

#[test]
fn hs2_k6gw4e_status_line_limits_read_the_same_through_the_plugin_on_both_wires() {
    let world = World::new();
    world.approve();
    let native = UsageReaders::native();
    let input = |name: &str| std::fs::read(world.fixtures.join("status-line").join(name)).unwrap();
    let at = 1_797_760_000_000;
    let json = |readers: &UsageReaders, name: &str| {
        readers
            .parse_claude_status_line(&input(name), at)
            .map(|report| serde_json::to_value(report).unwrap())
    };
    for wire in WIRES {
        let (_route, plugin) = world.plugin(wire);
        for name in ["limits.json", "no-limits.json", "no-session.json"] {
            assert_eq!(json(&plugin, name), json(&native, name), "{wire:?} {name}");
        }
        let limits = json(&plugin, "limits.json").unwrap();
        assert_eq!(limits["five_hour"]["percent_remaining"], 57.5);
        assert_eq!(limits["seven_day"]["percent_remaining"], 92.75);
        assert_eq!(limits["gateway_spend"]["limit_usd"], 10.0);
        let unknown = json(&plugin, "no-limits.json").unwrap();
        assert!(
            unknown["five_hour"].is_null() && unknown["gateway_spend"].is_null(),
            "no limit signal is invented: {unknown}"
        );
        assert!(unknown["context"].is_object());
        assert_eq!(json(&plugin, "no-session.json"), None);
        // The typed report becomes the same observation either way.
        let observation = |readers: &UsageReaders| {
            serde_json::to_value(
                readers
                    .parse_claude_status_line(&input("limits.json"), at)
                    .unwrap()
                    .into_observation(),
            )
            .unwrap()
        };
        assert_eq!(observation(&plugin), observation(&native));
    }
}

#[test]
fn hs2_k6gw4e_readers_stay_in_process_unless_the_package_is_approved_and_fall_back() {
    let world = World::new();
    let prices = world.prices();
    let transcript = world.transcript();
    let native = UsageReaders::native();
    let expected = follow_main(&native, &transcript, &prices);
    for wire in WIRES {
        let route = world.route(wire);
        assert!(
            !UsageReaders::admitted(Some(&route)).uses_plugin(),
            "{wire:?}: discovery grants nothing"
        );
        assert!(!UsageReaders::admitted(None).uses_plugin());
        assert!(matches!(
            route.host().status(DRIVE),
            Some(PluginStatus::Stopped)
        ));
    }
    world.approve();
    for wire in WIRES {
        let (route, plugin) = world.plugin(wire);
        assert_eq!(follow_main(&plugin, &transcript, &prices), expected);
        // A supervisor that stopped (server shutdown) cannot answer: the same read runs in
        // process with the same cursor, so the follow keeps going with the same result.
        route.host().shutdown_all();
        assert_eq!(follow_main(&plugin, &transcript, &prices), expected);
        let rollout = world.rollout(PARENT);
        let read = |readers: &UsageReaders| {
            readers
                .read_codex_rollout(&rollout, PARENT, live_after(), 0, &RolloutState::default())
                .unwrap()
        };
        assert_eq!(read(&plugin), read(&native));
    }
    // Changed package bytes no longer match the approval.
    let exe = world.drives.join(DRIVE).join("bin");
    let staged = std::fs::read_dir(&exe)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    {
        // Replace the file rather than append in place: Linux refuses to write an executable a
        // still-running plugin process holds open (ETXTBSY), but a rename over it is allowed.
        let mut bytes = std::fs::read(&staged).unwrap();
        bytes.push(0);
        let changed = staged.with_extension("changed");
        std::fs::write(&changed, &bytes).unwrap();
        std::fs::set_permissions(&changed, std::fs::metadata(&staged).unwrap().permissions())
            .unwrap();
        std::fs::rename(&changed, &staged).unwrap();
    }
    assert!(!UsageReaders::admitted(Some(&world.route(Wire::Json))).uses_plugin());
}
