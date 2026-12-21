<!-- hotsheet:begin section=ticket-driven-work v=10 -->

## Ticket-Driven Work

Hot Sheet workflow owns lifecycle, claims, phases/ETAs, follow-ups, feedback and completion (HS2-B39GQ9).

- Only live claims signal activity. `claim_count` counts past attempts.
- Check open tickets and code before feedback. Use `feedback_needed` for maintainer `CHOICE`. Restate every `CHOICE N: <question>` with all options listed. Never cite note IDs/ULIDs. Status, release waits and sandbox blockers use regular notes. Close tickets you created. Use captures and `CHOICE` options for visual tradeoffs.
- Re-read the whole ticket and new notes before each action. Quote the acted-on note in your result.
- Preserve scope and neighboring behavior/appearance; ticket collateral changes separately. Open named attachments, reference art, prior implementations and other projects before designing.
- Measure before performance/architecture restructuring; record the justification and close as not worth it when the number is small.
- Record `activity` at meaningful subtask starts/finishes, including repeats/reversals. Keep conclusions/decisions/recommendations in regular Markdown notes, optionally linked from activity.
- AI activity writes need a plain one-line outcome `note_summary` (preferably under 80 characters). Put details in the body.
- Multiline CLI notes use `--note-file <path>` or `--note-file -` with real newlines; `--allow-literal-backslash-n` is only for intentional literal escapes.

<!-- hotsheet:end section=ticket-driven-work -->
