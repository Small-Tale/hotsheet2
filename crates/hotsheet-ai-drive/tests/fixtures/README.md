# Protocol cassettes

Sanitized protocol-contract messages captured by the deliberate live verification in
HS2-CQ6B96 on 2026-08-24. The filenames pin the producing tool version. They contain no
prompts, credentials, user paths, or real session identifiers.

Fast CI replays these messages through the production usage parsers. Updating a fixture
requires a deliberate live run and a note explaining the observed protocol change; live
tests remain ignored and credentials-gated.

The OpenCode cassette pins ACP v1 initialize/session/update/prompt landmarks; its opt-in
live test exercises the same contract against `opencode acp`.

HS2-SW655F adds sanitized activity cassettes for Codex 0.152.1 and Claude Code
2.1.258. The Codex cassette pins the generated `item/completed` schema and its
`commandExecution`, `fileChange`, `plan`, and `mcpToolCall` item vocabulary. The Claude
cassette pins the `PreToolUse` hook stdin contract used by the installed permission hook;
the channel projects authoritative assistant `tool_use` blocks into that same contract.
Paths, ids, tool inputs, output, and diffs are synthetic or redacted. Credentialed drift
checks remain the ignored `HOTSHEET_CODEX_LIVE=1` and `HOTSHEET_CLAUDE_LIVE=1` tests;
ordinary gates never launch a model.

`opencode-1.17.18-session-push.json` (HS2-PEJ962) is a sanitized capture of OpenCode's own
HTTP server behind a TUI launched with `--port` and `OPENCODE_SERVER_PASSWORD`: session list /
create / TUI select, toast, `prompt_async`, TUI `execute-command`, the unknown-session `404`, and
the wrong-password `401`. `tests/opencode_session_push.rs` replays it through the production
session-push adapter and `ureq` port against a loopback fake server. The directory is a
placeholder; the password and machine paths are removed.

`claude-stream-subagent-synthetic.json` (HS2-RGMJSP) is **synthetic, not a live capture**: it
is assembled from Claude Code's documented stream-json record shapes to pin the channel's
mapping of `tool_result` echoes, `parent_tool_use_id` sub-agent records, a
`run_in_background` Bash call, and background-task `system` notifications. It stays as the
foreground `Task` and failed-tool edge case beside the live capture below.

`claude-2.1.302-stream-subagent.json` (HS2-NTP52W) is a sanitized **live** capture of
`claude -p --input-format stream-json --output-format stream-json --verbose
--include-hook-events --model haiku` driven like the single-turn channel (stdin closed at the
first `result`, read to EOF). One turn ran a `run_in_background` Bash call and an `Agent`
sub-agent. Shape differences from the synthetic cassette:

- The sub-agent tool is `Agent`, and it runs in the background by default.
- Sub-agent records add `agent_id`, `subagent_type`, and `task_description`.
- Task records carry `tool_use_id`.
- A `task_updated` `patch` precedes each `task_notification`, and `background_tasks_changed`
  lists the live tasks.
- The first `result` arrives while the background work still runs. Claude then self-starts a
  follow-up turn (a second `system init`, `result.origin.kind = "task-notification"`) before
  it exits.

Hook records (from the capturing user's own global hooks), thinking-token estimates, and
rate-limit events were dropped. Ids are aliased, and paths, signatures, timestamps, and
session ids are redacted.

HS2-FKM97G adds `codex-0.162.1-session-queue.json`: the Codex `SessionStart` and queued
`UserPromptSubmit` hook stdin, and `codex queue` success and unknown-thread output. Ids and paths
are synthetic. It pins that the hook `session_id` is the thread id `codex queue --thread` accepts.

`claude-2.1.302-resume-background.json` (HS2-4JPDJA) is the sanitized **live** `--resume`
turn that followed the sub-agent capture in the same session, driven the same single-turn way:
it starts a `run_in_background` command and replies at once, so its first `result` precedes
the task notification and a self-started follow-up turn. Its `total_cost_usd` values continue
from the resumed session's total (0.00577084), which pins the session-cumulative cost the
client-drive baseline subtracts.

`claude-2.1.302-inbox-message.json` (HS2-M15CHN) is a sanitized **live** capture. A real
interactive `claude` 2.1.302, started in a Hot Sheet terminal by a temp-store
`hotsheet-server`, reported its inbox socket through the `SessionStart` hook. The server then
posted these lines, and the idle session answered them as a new turn. At capture time the post
went through the spike's message route; the shared `claude-inbox` session-push adapter that
replaced it writes the same frame. The socket path, token, and session id are redacted. The
socket writes no reply.

`codex-0.177.0-turn-limit-schema.json` (HS2-1V5KRJ) is **schema-derived, not a live capture**.
A usage or rate limit cannot be triggered on demand. The turns follow the app-server schema that
`codex app-server generate-json-schema` writes for codex-cli 0.177.0: `TurnError
{message, codexErrorInfo, additionalDetails}` on a failed `turn/completed` and on the `error`
notification (with `willRetry`), and the `ThreadItem` vocabulary. Its `schema` section keeps the
generated `CodexErrorInfo` unit variants, item types, and required fields, which the tests check
the turns against. Text, paths, and ids are synthetic. Replace it with a sanitized live capture
when a limit is observed.

## Shared usage and limit fixtures (HS2-K6GW4E)

`usage/` is **synthetic, not a live capture**. It is assembled from the record shapes that
`claude_transcript_usage.rs`, `codex_rollout_watch.rs` and `claude_status_line.rs` already pin,
and its ids, paths, prompts and numbers are invented. `tests/ai_drive_usage.rs` reads it in
process and through the `ai-drive` plugin, and its recorded totals pin the move of these readers
behind the plugin boundary.

- `claude/projects/k6-project/k6-session.jsonl` is one main transcript. It holds streamed and
  stale snapshots of one message, a tool result, a malformed line, a sidechain row and a
  `parent_tool_use_id` row (neither counts), a sparse message, both interrupt marker forms, an
  unpriced model, a zero-usage row and an unterminated last line.
- `k6-session/subagents/` holds two background agents and one name that is not a plain id.
  HS2-V8K7FH reuses them for claim attribution.
- `codex/sessions/2026/12/20/` holds a parent rollout and a subagent child rollout whose
  `session_meta.parent_thread_id` names the parent. HS2-R3Y8Z7 reuses them for child-rollout
  counting.
  - The parent has an earlier turn before the report, two live turns, a context reading and a
    rate-limits-only `token_count` (no reading), and a command, a question and user input.
  - It ends with a typed `usage_limit_exceeded` halt and an unterminated last record.
- HS2-R3Y8Z7 adds subagent rollouts in the shape that codex-cli 0.179.0 writes. The shape was
  observed on a live `codex exec --subagents` turn in a synthetic project, and only record
  shapes and id relations were kept.
  - `...a6c2` is a second child whose first `session_meta` names its parent at the top level
    and under `source.subagent.thread_spawn`. It then copies the parent's history: the
    parent's meta, `task_started`, `turn_context`, `turn_aborted` and a failed
    `task_complete`, all with no usage. Its own turn has two responses and a context reading.
  - `2026/12/21/...a6c3` is a grandchild, spawned by `...a6c2` on the next day, that names
    its parent only under `source`.
  - `...a6d1` is a stranger's subagent, whose parent is not the session.
  - The recorded subagent totals of `...a6c1`, `...a6c2` and `...a6c3` are 88/14 tokens with
    17 cached.
- `status-line/` holds a status line with five-hour, seven-day and spend limits, one without
  `rate_limits` (no limit reading is invented), and one without a session.
- `prices.json` prices the fixture's priced model.
