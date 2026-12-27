//! Usage of a Codex session's subagents, from their own rollouts (HS2-R3Y8Z7, `docs/05`
//! §5.7, `docs/14`).
//!
//! A Codex subagent is a thread of its own, and it writes its own rollout beside its
//! parent's. The parent's rollout never holds the subagent's usage. Observed on codex-cli
//! 0.177.0 and 0.179.0 (`codex exec --subagents` and the TUI; record shapes and id
//! relations only, no content copied):
//!
//! - The child's file is `sessions/YYYY/MM/DD/rollout-<time>-<child>.jsonl`, created after
//!   the parent's. Its first record is a `session_meta` with `id` = the child,
//!   `parent_thread_id` = the thread that spawned it (also under
//!   `source.subagent.thread_spawn.parent_thread_id`, beside a `depth`), `forked_from_id`
//!   and `session_id` = the root session.
//! - The child then copies its parent's history: the parent's `session_meta`, then
//!   `task_started`, `turn_context` and `turn_aborted` records restamped after the child's
//!   creation. The copy holds no `token_usage_record`.
//! - The child's own `token_usage_record`s carry `thread_id` = the child and response ids
//!   that never appear in the parent's file.
//!
//! [`SubagentRollouts`] finds the rollouts whose `parent_thread_id` chain reaches a session,
//! from each file's first record only, and reads each with its own [`RolloutReader`].
//! Only usage is taken from them: a child's turn events (and its copy of the parent's) are
//! not the session's. The host records that usage under the session's own response key, so
//! it takes the parent turn's claim snapshot and each response counts once.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use time::OffsetDateTime;

use crate::codex_rollout_watch::{RolloutReader, RolloutSignal};
use crate::readers::UsageReaders;

/// What a rollout's first record says about its thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadLinkRead {
    /// The first record is not complete yet, or the file cannot be read now: ask again.
    Pending,
    /// Not the rollout of the thread its file is named for.
    NotSession,
    /// The thread the rollout belongs to, and the thread that spawned it.
    Thread {
        thread_id: String,
        parent_thread_id: Option<String>,
    },
}

/// A first record longer than this is not one Codex writes (about 30 KB observed).
const FIRST_RECORD_LIMIT: u64 = 1 << 20;

/// `rollout-YYYY-MM-DDTHH-MM-SS`: the creation-time prefix of a rollout's file name.
const TIME_PREFIX: usize = "rollout-0000-00-00T00-00-00".len();

/// A directory changed this recently may still gain an entry within its mtime's
/// resolution, so it is listed again on the next wake.
const SETTLED: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
struct FirstRecord {
    #[serde(rename = "type")]
    kind: String,
    payload: SessionMeta,
}

#[derive(Deserialize)]
struct SessionMeta {
    id: String,
    #[serde(default)]
    parent_thread_id: Option<String>,
    #[serde(default)]
    source: Option<serde_json::Value>,
}

/// A Codex thread id: a UUID, as the rollout file names carry.
fn is_thread_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// Read the thread link of the rollout at `path` from its first record only. Nothing else
/// in the file is read.
pub fn read_thread_link(path: &Path) -> ThreadLinkRead {
    let Ok(file) = File::open(path) else {
        return ThreadLinkRead::Pending;
    };
    let mut first = Vec::new();
    if BufReader::new(file.take(FIRST_RECORD_LIMIT))
        .read_until(b'\n', &mut first)
        .is_err()
    {
        return ThreadLinkRead::Pending;
    }
    if first.last() != Some(&b'\n') {
        return if first.len() as u64 >= FIRST_RECORD_LIMIT {
            ThreadLinkRead::NotSession
        } else {
            ThreadLinkRead::Pending
        };
    }
    let Ok(record) = serde_json::from_slice::<FirstRecord>(&first) else {
        return ThreadLinkRead::NotSession;
    };
    let named = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(&format!("-{}.jsonl", record.payload.id)));
    if record.kind != "session_meta" || !is_thread_id(&record.payload.id) || !named {
        return ThreadLinkRead::NotSession;
    }
    let spawned_by = record
        .payload
        .source
        .as_ref()
        .and_then(|source| source.pointer("/subagent/thread_spawn/parent_thread_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    ThreadLinkRead::Thread {
        thread_id: record.payload.id,
        parent_thread_id: record
            .payload
            .parent_thread_id
            .or(spawned_by)
            .filter(|parent| is_thread_id(parent)),
    }
}

/// [`read_thread_link`] for each path, in order: the tool-specific half of
/// [`SubagentRollouts`]' discovery, served in process or by the `ai_drive` plugin.
pub fn read_thread_links(paths: &[PathBuf]) -> Vec<ThreadLinkRead> {
    paths.iter().map(|path| read_thread_link(path)).collect()
}

struct Child {
    path: PathBuf,
    reader: RolloutReader,
}

/// The subagent rollouts of one session, followed beside the session's own rollout.
pub struct SubagentRollouts {
    session: String,
    live_after: OffsetDateTime,
    sessions: PathBuf,
    /// Each dated directory's mtime when it was last listed and had settled.
    listed: HashMap<PathBuf, SystemTime>,
    /// Each rollout whose link is known: its thread and parent, or `None` for a file that is
    /// not a thread's rollout.
    links: HashMap<PathBuf, Option<(String, Option<String>)>>,
    /// The descendants found so far, by thread id.
    children: BTreeMap<String, Child>,
}

impl SubagentRollouts {
    /// Follow the subagents of `session`, whose rollouts are under `sessions` (the Codex
    /// home's `sessions/`). Their records before `live_after` count nothing, as the
    /// session's own do not.
    pub fn new(sessions: &Path, session: &str, live_after: OffsetDateTime) -> Self {
        Self {
            session: session.to_owned(),
            live_after,
            sessions: sessions.to_owned(),
            listed: HashMap::new(),
            links: HashMap::new(),
            children: BTreeMap::new(),
        }
    }

    /// The rollouts of the descendants found so far.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.children.values().map(|child| child.path.as_path())
    }

    /// Find descendants created since the last call, then read what every descendant
    /// appended: their [`RolloutSignal::Usage`] only, in thread-id then file order.
    /// `parent_rollout` is the session's own rollout; a child is created after it, in its
    /// dated directory or a later one.
    pub fn read_usage(
        &mut self,
        readers: &UsageReaders,
        parent_rollout: &Path,
    ) -> Vec<RolloutSignal> {
        let candidates = self.unlinked(parent_rollout);
        if !candidates.is_empty() {
            let links = readers.read_codex_thread_links(&candidates);
            for (path, link) in candidates.into_iter().zip(links) {
                match link {
                    ThreadLinkRead::Pending => {}
                    ThreadLinkRead::NotSession => {
                        self.links.insert(path, None);
                    }
                    ThreadLinkRead::Thread {
                        thread_id,
                        parent_thread_id,
                    } => {
                        self.links.insert(path, Some((thread_id, parent_thread_id)));
                    }
                }
            }
            self.adopt();
        }
        let mut usage = Vec::new();
        for child in self.children.values_mut() {
            // Most wakes are another file's writes: an unchanged child needs no read.
            let Ok(len) = std::fs::metadata(&child.path).map(|meta| meta.len()) else {
                continue;
            };
            if len == child.reader.offset() {
                continue;
            }
            // A child that cannot be read now is read again on a later wake.
            if let Ok(signals) = child.reader.read_appended_with(readers, &child.path) {
                usage.extend(
                    signals
                        .into_iter()
                        .filter(|signal| matches!(signal, RolloutSignal::Usage(_))),
                );
            }
        }
        usage
    }

    /// Take every linked rollout whose parent chain reaches the session, until no more do.
    fn adopt(&mut self) {
        loop {
            let found: Vec<(String, PathBuf)> = self
                .links
                .iter()
                .filter_map(|(path, link)| {
                    let (thread, parent) = link.as_ref()?;
                    let parent = parent.as_deref()?;
                    let reaches = parent == self.session || self.children.contains_key(parent);
                    (reaches && thread != &self.session && !self.children.contains_key(thread))
                        .then(|| (thread.clone(), path.clone()))
                })
                .collect();
            if found.is_empty() {
                return;
            }
            for (thread, path) in found {
                let reader = RolloutReader::new(&thread, self.live_after);
                self.children
                    .entry(thread)
                    .or_insert(Child { path, reader });
            }
        }
    }

    /// The rollouts created no earlier than `parent_rollout` whose link is not known yet,
    /// from the dated directories that changed since they were last listed.
    fn unlinked(&mut self, parent_rollout: &Path) -> Vec<PathBuf> {
        let Some(floor) = Floor::of(&self.sessions, parent_rollout) else {
            return Vec::new();
        };
        let now = SystemTime::now();
        let mut found = Vec::new();
        for day in dated_dirs(&self.sessions, &floor) {
            let Ok(modified) = std::fs::metadata(&day).and_then(|meta| meta.modified()) else {
                continue;
            };
            if self.listed.get(&day) == Some(&modified) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&day) else {
                continue;
            };
            let first_day = day == floor.day;
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let path = entry.path();
                if !name.starts_with("rollout-")
                    || !name.ends_with(".jsonl")
                    || path == parent_rollout
                    || self.links.contains_key(&path)
                    || (first_day && name.get(..TIME_PREFIX) < Some(floor.time.as_str()))
                    || !entry.file_type().is_ok_and(|kind| kind.is_file())
                {
                    continue;
                }
                found.push(path);
            }
            // A directory still changing may gain an entry within its mtime's resolution.
            if now.duration_since(modified).is_ok_and(|age| age >= SETTLED) {
                self.listed.insert(day, modified);
            }
        }
        found.sort();
        found
    }
}

/// The session rollout's dated directory and creation time: no child is older.
struct Floor {
    /// `YYYY`, `MM`, `DD`.
    date: [String; 3],
    day: PathBuf,
    time: String,
}

impl Floor {
    fn of(sessions: &Path, rollout: &Path) -> Option<Self> {
        let relative = rollout.strip_prefix(sessions).ok()?;
        let parts: Vec<&str> = relative
            .components()
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<_>>()?;
        let [year, month, day, name] = parts.as_slice() else {
            return None;
        };
        Some(Self {
            date: [(*year).to_owned(), (*month).to_owned(), (*day).to_owned()],
            day: rollout.parent()?.to_owned(),
            time: name.get(..TIME_PREFIX)?.to_owned(),
        })
    }
}

/// The `YYYY/MM/DD` directories under `sessions` on or after `floor`'s date, oldest first.
fn dated_dirs(sessions: &Path, floor: &Floor) -> Vec<PathBuf> {
    fn children(dir: &Path) -> Vec<(String, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut found: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| Some((entry.file_name().to_str()?.to_owned(), entry.path())))
            .collect();
        found.sort();
        found
    }
    let [year, month, day] = &floor.date;
    let mut days = Vec::new();
    for (y, year_dir) in children(sessions) {
        if &y < year {
            continue;
        }
        for (m, month_dir) in children(&year_dir) {
            if (&y, &m) < (year, month) {
                continue;
            }
            for (d, day_dir) in children(&month_dir) {
                if (&y, &m, &d) >= (year, month, day) {
                    days.push(day_dir);
                }
            }
        }
    }
    days
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use time::format_description::well_known::Rfc3339;

    const PARENT: &str = "00000000-0000-7000-8000-0000000007a1";
    const CHILD: &str = "00000000-0000-7000-8000-0000000007c1";
    const GRANDCHILD: &str = "00000000-0000-7000-8000-0000000007c2";
    const STRANGER: &str = "00000000-0000-7000-8000-0000000007d1";

    fn at(value: &str) -> OffsetDateTime {
        OffsetDateTime::parse(value, &Rfc3339).unwrap()
    }

    fn line(value: serde_json::Value) -> String {
        format!("{value}\n")
    }

    /// A 0.179-shaped first record: top-level and spawn-source parent, root session id.
    fn child_meta(id: &str, parent: &str, top_level: bool) -> String {
        let mut payload = json!({
            "id": id, "session_id": PARENT, "forked_from_id": parent,
            "originator": "codex_exec", "cli_version": "0.179.0",
            "source": {"subagent": {"thread_spawn": {
                "parent_thread_id": parent, "depth": 1, "agent_path": "/root/a",
                "agent_nickname": "Synthetic", "agent_role": null}}},
            "subagent_history_start_ordinal": 4,
        });
        if top_level {
            payload["parent_thread_id"] = json!(parent);
        }
        line(json!({"timestamp":"2026-12-26T10:00:05Z","type":"session_meta","payload":payload}))
    }

    fn usage(ts: &str, thread: &str, response: &str, input: u64, output: u64) -> String {
        line(
            json!({"timestamp":ts,"type":"token_usage_record","payload":{
            "thread_id":thread,"turn_id":"c1","session_id":PARENT,"root_turn_id":"c1",
            "response_id":response,"model":"gpt-synthetic-mini",
            "usage":{"input_tokens":input,"cached_input_tokens":1,"output_tokens":output,
                "reasoning_output_tokens":0,"total_tokens":input+output}}}),
        )
    }

    /// The parent history a child copies after its own meta: restamped turn events, no
    /// usage.
    fn copied_history(parent: &str) -> String {
        [
            line(
                json!({"timestamp":"2026-12-26T10:00:05Z","type":"session_meta","payload":{"id":parent,"session_id":PARENT,"source":"exec"}}),
            ),
            line(
                json!({"timestamp":"2026-12-26T10:00:05Z","type":"event_msg","payload":{"type":"task_started","turn_id":"p1"}}),
            ),
            line(
                json!({"timestamp":"2026-12-26T10:00:05Z","type":"turn_context","payload":{"turn_id":"p1","model":"gpt-parent"}}),
            ),
            line(
                json!({"timestamp":"2026-12-26T10:00:05Z","type":"event_msg","payload":{"type":"turn_aborted","turn_id":"p1"}}),
            ),
            line(
                json!({"timestamp":"2026-12-26T10:00:05Z","type":"event_msg","payload":{"type":"task_complete","turn_id":"p1","error":{"codex_error_info":"other","message":"copied"}}}),
            ),
            line(
                json!({"timestamp":"2026-12-26T10:00:06Z","type":"turn_context","payload":{"turn_id":"c1","model":"gpt-synthetic-mini"}}),
            ),
        ]
        .concat()
    }

    struct Home {
        _dir: tempfile::TempDir,
        sessions: PathBuf,
        parent: PathBuf,
    }

    fn home() -> Home {
        let dir = tempfile::tempdir().unwrap();
        let sessions = hotsheet_sync::paths::canonicalize(dir.path())
            .unwrap()
            .join("sessions");
        let day = sessions.join("2026/12/26");
        std::fs::create_dir_all(&day).unwrap();
        let parent = day.join(format!("rollout-2026-12-26T10-00-00-{PARENT}.jsonl"));
        std::fs::write(
            &parent,
            line(
                json!({"timestamp":"2026-12-26T10:00:00Z","type":"session_meta","payload":{"id":PARENT,"session_id":PARENT,"source":"exec"}}),
            ),
        )
        .unwrap();
        Home {
            _dir: dir,
            sessions,
            parent,
        }
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    fn tokens(signals: &[RolloutSignal]) -> Vec<(String, u64, u64)> {
        signals
            .iter()
            .map(|signal| match signal {
                RolloutSignal::Usage(usage) => {
                    (usage.response_id.clone(), usage.tokens_in, usage.tokens_out)
                }
                other => panic!("children deliver usage only, got {other:?}"),
            })
            .collect()
    }

    #[test]
    fn hs2_r3y8z7_thread_links_come_from_the_first_record_only() {
        let home = home();
        let day = home.sessions.join("2026/12/26");
        let child = day.join(format!("rollout-2026-12-26T10-00-05-{CHILD}.jsonl"));
        write(&child, &child_meta(CHILD, PARENT, true));
        let spawn_only = day.join(format!("rollout-2026-12-26T10-00-06-{GRANDCHILD}.jsonl"));
        write(&spawn_only, &child_meta(GRANDCHILD, CHILD, false));
        let partial = day.join(format!("rollout-2026-12-26T10-00-07-{STRANGER}.jsonl"));
        write(
            &partial,
            r#"{"timestamp":"2026-12-26T10:00:07Z","type":"sess"#,
        );
        let misnamed = day.join(format!("rollout-2026-12-26T10-00-08-{PARENT}x.jsonl"));
        write(&misnamed, &child_meta(CHILD, PARENT, true));
        let not_meta = day.join(format!("rollout-2026-12-26T10-00-09-{STRANGER}.jsonl"));
        write(
            &not_meta,
            &usage("2026-12-26T10:00:09Z", STRANGER, "r", 1, 1),
        );
        let oversized = day.join("rollout-2026-12-26T10-00-10-oversized.jsonl");
        write(&oversized, &"x".repeat(FIRST_RECORD_LIMIT as usize + 1));
        let links = read_thread_links(&[
            home.parent.clone(),
            child.clone(),
            spawn_only,
            partial.clone(),
            misnamed,
            not_meta,
            oversized,
            day.join("absent.jsonl"),
        ]);
        assert_eq!(
            links,
            [
                ThreadLinkRead::Thread {
                    thread_id: PARENT.into(),
                    parent_thread_id: None
                },
                ThreadLinkRead::Thread {
                    thread_id: CHILD.into(),
                    parent_thread_id: Some(PARENT.into())
                },
                ThreadLinkRead::Thread {
                    thread_id: GRANDCHILD.into(),
                    parent_thread_id: Some(CHILD.into())
                },
                ThreadLinkRead::Pending,
                ThreadLinkRead::NotSession,
                ThreadLinkRead::NotSession,
                ThreadLinkRead::NotSession,
                ThreadLinkRead::Pending,
            ]
        );
        // The first record completing settles a pending file.
        write(&partial, "ion_meta\"}\n");
        assert_eq!(read_thread_link(&partial), ThreadLinkRead::NotSession);
    }

    #[test]
    fn hs2_r3y8z7_descendants_count_usage_once_and_nothing_else() {
        let home = home();
        let live_after = at("2026-12-26T10:00:01Z");
        let mut follow = SubagentRollouts::new(&home.sessions, PARENT, live_after);
        let readers = UsageReaders::native();
        assert!(follow.read_usage(&readers, &home.parent).is_empty());

        let day = home.sessions.join("2026/12/26");
        // Older than the parent's rollout, a stranger's, and one before the report.
        let older = day.join(format!("rollout-2026-12-26T09-59-59-{STRANGER}.jsonl"));
        write(
            &older,
            &(child_meta(STRANGER, PARENT, true)
                + &usage("2026-12-26T10:00:02Z", STRANGER, "r-older", 9, 9)),
        );
        let stranger = day.join(format!("rollout-2026-12-26T10-00-02-{STRANGER}.jsonl"));
        write(
            &stranger,
            &(child_meta(STRANGER, "00000000-0000-7000-8000-0000000007ff", true)
                + &usage("2026-12-26T10:00:02Z", STRANGER, "r-stranger", 9, 9)),
        );
        let child = day.join(format!("rollout-2026-12-26T10-00-05-{CHILD}.jsonl"));
        write(
            &child,
            &(child_meta(CHILD, PARENT, true)
                + &copied_history(PARENT)
                + &usage("2026-12-26T10:00:00Z", CHILD, "r-before-report", 7, 7)
                + &usage("2026-12-26T10:00:06Z", CHILD, "r-c1", 40, 4)),
        );
        // A grandchild on the next day, spawned by the child, found by the chain even when
        // it is listed before its parent's link is known.
        let next_day = home.sessions.join("2026/12/27");
        let grandchild = next_day.join(format!("rollout-2026-12-27T00-00-01-{GRANDCHILD}.jsonl"));
        write(
            &grandchild,
            &(child_meta(GRANDCHILD, CHILD, false)
                + &copied_history(CHILD)
                + &usage("2026-12-27T00:00:02Z", GRANDCHILD, "r-g1", 5, 1)),
        );
        let signals = follow.read_usage(&readers, &home.parent);
        assert_eq!(
            tokens(&signals),
            [("r-c1".into(), 40, 4), ("r-g1".into(), 5, 1)],
            "copied turn events, pre-report records, strangers and older files count nothing"
        );
        let RolloutSignal::Usage(first) = &signals[0] else {
            unreachable!()
        };
        assert_eq!(first.model.as_deref(), Some("gpt-synthetic-mini"));
        assert_eq!(first.cache_read_in, 1);
        let mut paths: Vec<_> = follow.paths().map(Path::to_owned).collect();
        paths.sort();
        assert_eq!(paths, [child.clone(), grandchild.clone()]);

        // Nothing new: nothing again. Appends count once each.
        assert!(follow.read_usage(&readers, &home.parent).is_empty());
        write(&child, &usage("2026-12-26T10:00:07Z", CHILD, "r-c2", 3, 2));
        write(&grandchild, r#"{"timestamp":"2026-12-27T00:00:03Z","#);
        assert_eq!(
            tokens(&follow.read_usage(&readers, &home.parent)),
            [("r-c2".into(), 3, 2)],
            "a partly written record waits"
        );

        // A second subagent appears in a directory that was already listed.
        let second = day.join(format!(
            "rollout-2026-12-26T10-00-09-{}.jsonl",
            "00000000-0000-7000-8000-0000000007c3"
        ));
        write(
            &second,
            &(child_meta("00000000-0000-7000-8000-0000000007c3", PARENT, true)
                + &usage(
                    "2026-12-26T10:00:09Z",
                    "00000000-0000-7000-8000-0000000007c3",
                    "r-s1",
                    2,
                    2,
                )),
        );
        assert_eq!(
            tokens(&follow.read_usage(&readers, &home.parent)),
            [("r-s1".into(), 2, 2)]
        );

        // A restarted follow (server restart, terminal resume) reads every child again from
        // the report time; the host's per-response checkpoint keeps the totals.
        let mut again = SubagentRollouts::new(&home.sessions, PARENT, live_after);
        let mut replayed: Vec<_> = tokens(&again.read_usage(&readers, &home.parent))
            .into_iter()
            .map(|(id, ..)| id)
            .collect();
        replayed.sort();
        assert_eq!(replayed, ["r-c1", "r-c2", "r-g1", "r-s1"]);
        // A later report time (a resumed session) skips the earlier turns' responses.
        let mut resumed = SubagentRollouts::new(&home.sessions, PARENT, at("2026-12-26T10:00:08Z"));
        let mut later: Vec<_> = tokens(&resumed.read_usage(&readers, &home.parent))
            .into_iter()
            .map(|(id, ..)| id)
            .collect();
        later.sort();
        assert_eq!(later, ["r-g1", "r-s1"]);
    }

    /// A settled directory is listed again only when its mtime moves, which a new entry
    /// does. Unix only: Windows cannot open a directory to set its times through `std`.
    #[cfg(unix)]
    #[test]
    fn hs2_r3y8z7_a_settled_directory_is_listed_again_only_when_it_changes() {
        let home = home();
        let day = home.sessions.join("2026/12/26");
        let set_mtime = |at: SystemTime| {
            File::open(&day).unwrap().set_modified(at).unwrap();
        };
        let old = SystemTime::now() - Duration::from_secs(60);
        set_mtime(old);
        let mut follow = SubagentRollouts::new(&home.sessions, PARENT, at("2026-12-26T10:00:01Z"));
        let readers = UsageReaders::native();
        assert!(follow.read_usage(&readers, &home.parent).is_empty());
        let child = day.join(format!("rollout-2026-12-26T10-00-05-{CHILD}.jsonl"));
        write(
            &child,
            &(child_meta(CHILD, PARENT, true)
                + &usage("2026-12-26T10:00:06Z", CHILD, "r-c1", 1, 1)),
        );
        // The same mtime: the listing is not repeated.
        set_mtime(old);
        assert!(follow.read_usage(&readers, &home.parent).is_empty());
        set_mtime(old + Duration::from_secs(1));
        assert_eq!(
            tokens(&follow.read_usage(&readers, &home.parent)),
            [("r-c1".into(), 1, 1)]
        );
    }

    #[test]
    fn hs2_r3y8z7_a_rollout_outside_dated_directories_has_no_children() {
        let home = home();
        let loose = home
            .sessions
            .join(format!("rollout-2026-12-26T10-00-00-{PARENT}.jsonl"));
        std::fs::write(&loose, "").unwrap();
        let mut follow = SubagentRollouts::new(&home.sessions, PARENT, at("2026-12-26T10:00:01Z"));
        write(
            &home.sessions.join(format!(
                "2026/12/26/rollout-2026-12-26T10-00-05-{CHILD}.jsonl"
            )),
            &(child_meta(CHILD, PARENT, true)
                + &usage("2026-12-26T10:00:06Z", CHILD, "r-c1", 1, 1)),
        );
        assert!(
            follow
                .read_usage(&UsageReaders::native(), &loose)
                .is_empty()
        );
        assert_eq!(follow.paths().count(), 0);
    }
}
