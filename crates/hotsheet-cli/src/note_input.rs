//! Shared CLI note input for local and provider ticket edits.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub(super) fn read_note_input(
    note: Option<String>,
    note_file: Option<PathBuf>,
    allow_literal_backslash_n: bool,
) -> Result<Option<String>> {
    let Some(path) = note_file else {
        if !allow_literal_backslash_n
            && note
                .as_deref()
                .is_some_and(contains_literal_backslash_n_outside_code)
        {
            bail!(
                "--note contains a literal \\n sequence outside Markdown code; use --note-file \
                 <path> or --note-file - for multiline Markdown with real line breaks, or pass \
                 --allow-literal-backslash-n when the text is intentional"
            );
        }
        return Ok(note);
    };
    let text = if path == Path::new("-") {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .context("failed to read note body from stdin")?;
        text
    } else {
        std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read note body from {}", path.display()))?
    };
    Ok(Some(text))
}

fn contains_literal_backslash_n_outside_code(markdown: &str) -> bool {
    let bytes = markdown.as_bytes();
    let mut index = 0;
    let mut inline_ticks = None;
    let mut fenced_ticks = None;

    while index < bytes.len() {
        if bytes[index] == b'`' {
            let run = backtick_run(bytes, index);
            let fence_position = is_fence_position(bytes, index);

            if let Some(opening_run) = fenced_ticks {
                if fence_position && run >= opening_run && fence_closes_line(bytes, index + run) {
                    fenced_ticks = None;
                }
            } else if let Some(opening_run) = inline_ticks {
                if run == opening_run {
                    inline_ticks = None;
                }
            } else if !is_backslash_escaped(bytes, index) {
                if run >= 3 && fence_position {
                    fenced_ticks = Some(run);
                } else if has_matching_backtick_run(bytes, index + run, run) {
                    inline_ticks = Some(run);
                }
            }
            index += run;
            continue;
        }

        if inline_ticks.is_none()
            && fenced_ticks.is_none()
            && bytes[index] == b'\\'
            && bytes.get(index + 1) == Some(&b'n')
        {
            return true;
        }
        index += 1;
    }
    false
}

fn backtick_run(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .take_while(|byte| **byte == b'`')
        .count()
}

fn is_fence_position(bytes: &[u8], index: usize) -> bool {
    let line_start = bytes[..index]
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |newline| newline + 1);
    index - line_start <= 3 && bytes[line_start..index].iter().all(|byte| *byte == b' ')
}

fn fence_closes_line(bytes: &[u8], after_run: usize) -> bool {
    bytes[after_run..]
        .iter()
        .take_while(|byte| **byte != b'\n')
        .all(|byte| byte.is_ascii_whitespace())
}

fn is_backslash_escaped(bytes: &[u8], index: usize) -> bool {
    bytes[..index]
        .iter()
        .rev()
        .take_while(|byte| **byte == b'\\')
        .count()
        % 2
        == 1
}

fn has_matching_backtick_run(bytes: &[u8], mut index: usize, expected: usize) -> bool {
    while index < bytes.len() {
        if bytes[index] != b'`' {
            index += 1;
            continue;
        }
        let run = backtick_run(bytes, index);
        if run == expected {
            return true;
        }
        index += run;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_bgjvs2_inline_input_preserves_code_and_explicit_literals() {
        let accepts = [
            "Title\n\nBody with real newlines",
            r"Inline `\n` is code.",
            r"Inline ``literal `\n`` supports a shorter run.",
            "Example:\n````text\n```\nfirst\\nsecond\n````",
        ];
        for markdown in accepts {
            assert_eq!(
                read_note_input(Some(markdown.to_owned()), None, false)
                    .unwrap()
                    .as_deref(),
                Some(markdown)
            );
        }

        for markdown in [
            r"Inline `\n` followed by prose \n",
            r"An unclosed ` span does not hide \n",
            "Example:\n```text\nfirst\\nsecond\n```\nProse \\n",
        ] {
            let error = read_note_input(Some(markdown.to_owned()), None, false).unwrap_err();
            assert!(error.to_string().contains("--note-file -"), "{error}");
            assert_eq!(
                read_note_input(Some(markdown.to_owned()), None, true)
                    .unwrap()
                    .as_deref(),
                Some(markdown)
            );
        }
    }

    #[test]
    fn hs2_bgjvs2_note_file_takes_precedence_and_preserves_input() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("note.md");
        let markdown = "A literal \\n and a real newline.\n";
        std::fs::write(&path, markdown).unwrap();
        assert_eq!(
            read_note_input(Some(r"ignored \n".to_owned()), Some(path), false)
                .unwrap()
                .as_deref(),
            Some(markdown)
        );
        let missing = directory.path().join("missing.md");
        assert_eq!(
            read_note_input(None, Some(missing.clone()), false)
                .unwrap_err()
                .to_string(),
            format!("failed to read note body from {}", missing.display())
        );
        assert_eq!(read_note_input(None, None, false).unwrap(), None);
    }
}
