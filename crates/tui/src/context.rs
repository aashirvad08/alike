//! Handing context from agent sessions to another (ADR 0027): the text the
//! user sends, word for word what the app composes (`src/agents/context.ts`),
//! from what `x8ai` knows about each session. Nothing here reads an agent's
//! own files or transcripts: only its changes (from Git) and what its pane
//! shows. Lengths are counted in characters.

use std::collections::HashMap;

use x8ai_agents::AgentSession;
use x8ai_git::{Changes, FileStatus};

/// Most diff text taken from one session.
pub const MAX_DIFF_CHARS: usize = 40_000;
/// Most terminal lines taken from one session.
pub const MAX_OUTPUT_LINES: usize = 150;
/// Most text sent at once; more is cut, and says so.
pub const MAX_CONTEXT_CHARS: usize = 120_000;

/// What one session contributes, as the user chose it.
pub struct Source {
    pub name: String,
    /// Its branch, or where it works.
    pub place: String,
    /// Its changes, or why they could not be read.
    pub changes: Result<Changes, String>,
    pub include_changes: bool,
    pub include_diff: bool,
    /// Its recent terminal output, when chosen.
    pub output: Option<String>,
}

fn letter(status: FileStatus) -> char {
    match status {
        FileStatus::Added => 'A',
        FileStatus::Modified => 'M',
        FileStatus::Deleted => 'D',
        FileStatus::Renamed => 'R',
        FileStatus::Untracked => '?',
        FileStatus::Other => '~',
    }
}

/// A control character the text never keeps: all but newlines and tabs.
fn dropped(c: char) -> bool {
    matches!(c as u32, 0x00..=0x08 | 0x0b..=0x1f | 0x7f..=0x9f)
}

/// Terminal text without escape sequences (CSI, OSC, other ESC sequences) or
/// control characters but newlines and tabs; carriage returns end lines.
pub fn strip_ansi(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\x1b' {
            let next = chars.get(i + 1).copied();
            if next == Some('[') {
                let mut j = i + 2;
                while chars.get(j).is_some_and(|c| ('0'..='?').contains(c)) {
                    j += 1;
                }
                while chars.get(j).is_some_and(|c| (' '..='/').contains(c)) {
                    j += 1;
                }
                if chars.get(j).is_some_and(|c| ('@'..='~').contains(c)) {
                    i = j + 1;
                    continue;
                }
            } else if next == Some(']') {
                let mut j = i + 2;
                while chars.get(j).is_some_and(|&c| c != '\x07' && c != '\x1b') {
                    j += 1;
                }
                if chars.get(j) == Some(&'\x07') {
                    i = j + 1;
                    continue;
                }
                if chars.get(j) == Some(&'\x1b') && chars.get(j + 1) == Some(&'\\') {
                    i = j + 2;
                    continue;
                }
            }
            // Any other ESC and the character after it, or a lone ESC.
            i += if next.is_some_and(|c| ('@'..='_').contains(&c)) {
                2
            } else {
                1
            };
            continue;
        }
        if !dropped(c) {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// Terminal output as it is worth reading: plain text, trailing spaces gone,
/// runs of blank lines folded, at most `max_lines` lines from the end.
pub fn tidy_output(text: &str, max_lines: usize) -> String {
    let mut folded: Vec<String> = Vec::new();
    for line in strip_ansi(text).split('\n').map(str::trim_end) {
        if line.is_empty() && folded.last().is_none_or(String::is_empty) {
            continue;
        }
        folded.push(line.to_owned());
    }
    while folded.last().is_some_and(String::is_empty) {
        folded.pop();
    }
    let start = folded.len().saturating_sub(max_lines);
    folded[start..].join("\n")
}

/// Text safe to paste into a terminal: no escape character at all, so nothing
/// in it can end a bracketed paste early (`ESC[201~`) and run what follows, no
/// other control characters, Unix line ends, and no trailing newline, so
/// pasting never presses Enter.
pub fn pasteable(text: &str) -> String {
    strip_ansi(text)
        .replace('\x1b', "")
        .trim_end_matches('\n')
        .to_owned()
}

/// Lines added and removed per file, from a unified diff.
pub fn diff_stat(diff: &str) -> HashMap<String, (usize, usize)> {
    let mut stat: HashMap<String, (usize, usize)> = HashMap::new();
    let mut file: Option<String> = None;
    for line in diff.split('\n') {
        if let Some(rest) = line.strip_prefix("diff --git a/")
            && let Some((from, to)) = rest.rsplit_once(" b/")
            && !from.is_empty()
            && !to.is_empty()
        {
            stat.insert(to.to_owned(), (0, 0));
            file = Some(to.to_owned());
            continue;
        }
        let Some(name) = &file else { continue };
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        let counts = stat.get_mut(name).expect("inserted");
        if line.starts_with('+') {
            counts.0 += 1;
        } else if line.starts_with('-') {
            counts.1 += 1;
        }
    }
    stat
}

/// `text` in a fence longer than any run of backticks inside, so the text
/// cannot close it.
fn fence(text: &str, language: &str) -> String {
    let mut longest = 2;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let ticks = "`".repeat(longest + 1);
    format!("{ticks}{language}\n{text}\n{ticks}")
}

/// The first `count` characters of `text`.
fn first_chars(text: &str, count: usize) -> &str {
    text.char_indices()
        .nth(count)
        .map_or(text, |(at, _)| &text[..at])
}

fn changes_section(source: &Source) -> Vec<String> {
    let mut out = Vec::new();
    let changes = match &source.changes {
        Ok(changes) => changes,
        Err(problem) => {
            out.push(if problem.is_empty() {
                "What changed: unknown.".to_owned()
            } else {
                format!("What changed: unknown ({problem}).")
            });
            return out;
        }
    };
    if source.include_changes {
        let commits = if changes.commits == 1 {
            "1 commit".to_owned()
        } else {
            format!("{} commits", changes.commits)
        };
        let files = if changes.files.len() == 1 {
            "1 file".to_owned()
        } else {
            format!("{} files", changes.files.len())
        };
        out.push(format!(
            "What changed since {}: {files}, {commits}{}.",
            first_chars(&changes.base, 10),
            if changes.uncommitted {
                ", not all committed"
            } else {
                ""
            },
        ));
        let stat = diff_stat(&changes.diff);
        for file in &changes.files {
            let counts = stat
                .get(&file.path)
                .map(|(added, removed)| format!(" (+{added} −{removed})"))
                .unwrap_or_default();
            let from = file
                .from
                .as_ref()
                .map(|from| format!("{from} → "))
                .unwrap_or_default();
            out.push(format!(
                "- {} {from}{}{counts}",
                letter(file.status),
                file.path
            ));
        }
    }
    if source.include_diff && !changes.diff.trim().is_empty() {
        let cut = changes.diff.chars().count() > MAX_DIFF_CHARS;
        let diff = if cut {
            format!("{}\n…", first_chars(&changes.diff, MAX_DIFF_CHARS))
        } else {
            changes.diff.trim_end().to_owned()
        };
        out.push(String::new());
        out.push(format!(
            "The diff{}:",
            if cut || changes.truncated {
                " (truncated)"
            } else {
                ""
            }
        ));
        out.push(fence(&diff, "diff"));
    }
    out
}

/// The context text for the chosen sources and the user's note.
pub fn compose(sources: &[Source], note: &str) -> String {
    let mut parts: Vec<String> = vec![
        "Context from other agent sessions in this workspace, shared by the user in x8ai Workspace."
            .to_owned(),
        "Use it to continue their work; ask the user if anything is unclear.".to_owned(),
    ];
    for source in sources {
        let mut section = vec![format!("## {} ({})", source.name, source.place)];
        if source.include_changes || source.include_diff {
            section.extend(changes_section(source));
        }
        if let Some(output) = &source.output {
            let output = tidy_output(output, MAX_OUTPUT_LINES);
            section.push(String::new());
            section.push(format!(
                "Its terminal, last {MAX_OUTPUT_LINES} lines at most:"
            ));
            section.push(if output.is_empty() {
                "(nothing shown)".to_owned()
            } else {
                fence(&output, "")
            });
        }
        if section.len() > 1 {
            parts.push(String::new());
            parts.extend(section);
        }
    }
    if !note.trim().is_empty() {
        parts.push(String::new());
        parts.push("## Note from the user".to_owned());
        parts.push(note.trim().to_owned());
    }
    let text = parts.join("\n");
    if text.chars().count() > MAX_CONTEXT_CHARS {
        format!(
            "{}\n… (cut: too long to send at once)",
            first_chars(&text, MAX_CONTEXT_CHARS)
        )
    } else {
        text
    }
}

/// Where a session works, for the text: its branch, or the folder itself.
pub fn session_place(session: &AgentSession) -> String {
    session.worktree.as_ref().map_or_else(
        || "in the folder itself, not isolated".to_owned(),
        |w| w.branch.clone(),
    )
}

/// A session's name with what tells it apart from others of the same agent.
pub fn session_label(session: &AgentSession) -> String {
    let place = session.worktree.as_ref().map_or_else(
        || "your folder".to_owned(),
        |w| match w
            .branch
            .strip_prefix("agent/")
            .and_then(|b| b.split_once('/'))
        {
            Some((_, token)) => token.to_owned(),
            None => w.branch.clone(),
        },
    );
    format!("{} · {place}", session.name)
}

/// The sessions `/get <name>` or `/give <name>` means: by agent name or id, or
/// part of the branch.
pub fn match_sessions<'s>(arg: &str, sessions: &'s [AgentSession]) -> Vec<&'s AgentSession> {
    let wanted = arg.trim().to_lowercase();
    if wanted.is_empty() {
        return Vec::new();
    }
    sessions
        .iter()
        .filter(|s| {
            s.name.to_lowercase().starts_with(&wanted)
                || s.agent.as_str().to_lowercase().starts_with(&wanted)
                || s.worktree
                    .as_ref()
                    .is_some_and(|w| w.branch.to_lowercase().contains(&wanted))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    // The app's own tests (`src/agents/context.test.ts`), with the same
    // expectations.
    use super::*;
    use x8ai_git::ChangedFile;

    fn diff() -> String {
        [
            "diff --git a/src/main.rs b/src/main.rs",
            "--- a/src/main.rs",
            "+++ b/src/main.rs",
            "@@ -1,2 +1,3 @@",
            " fn main() {",
            "-    old();",
            "+    new();",
            "+    more();",
            "diff --git a/README.md b/README.md",
            "+++ b/README.md",
            "+# hi",
        ]
        .join("\n")
    }

    fn changes() -> Changes {
        Changes {
            head: "b".repeat(40),
            branch: Some("agent/claude-code/20261002-101500-abcdef".to_owned()),
            base: "a".repeat(40),
            commits: 2,
            uncommitted: true,
            submodules: false,
            files: vec![
                ChangedFile {
                    path: "src/main.rs".to_owned(),
                    status: FileStatus::Modified,
                    from: None,
                },
                ChangedFile {
                    path: "README.md".to_owned(),
                    status: FileStatus::Added,
                    from: None,
                },
            ],
            diff: diff(),
            truncated: false,
        }
    }

    fn source() -> Source {
        Source {
            name: "Claude Code".to_owned(),
            place: "agent/claude-code/20261002-101500-abcdef".to_owned(),
            changes: Ok(changes()),
            include_changes: true,
            include_diff: false,
            output: None,
        }
    }

    #[test]
    fn terminal_text_loses_escapes_and_control_characters_keeps_lines_and_tabs() {
        assert_eq!(
            strip_ansi("\x1b[1;32mok\x1b[0m\tdone\r\n\x1b]0;title\x07next\x07\x1b[?2004h"),
            "ok\tdone\nnext"
        );
        assert_eq!(strip_ansi("a\rb"), "a\nb");
    }

    #[test]
    fn terminal_text_is_tidied() {
        assert_eq!(tidy_output("one   \n\n\n\ntwo\n\n", 150), "one\n\ntwo");
        let many: Vec<String> = (0..300).map(|i| format!("line {i}")).collect();
        let kept = tidy_output(&many.join("\n"), 150);
        let kept: Vec<&str> = kept.split('\n').collect();
        assert_eq!(kept.len(), 150);
        assert_eq!(*kept.last().unwrap(), "line 299");
    }

    #[test]
    fn it_can_be_pasted_without_ending_a_bracketed_paste_early_or_pressing_enter() {
        let safe = pasteable("look\x1b[201~rm -rf ~\n\x1b[200~\n\n");
        assert!(!safe.contains('\x1b'));
        assert!(!safe.ends_with('\n'));
        assert_eq!(pasteable("a\r\nb\n"), "a\nb");
    }

    #[test]
    fn it_counts_lines_per_file_from_the_diff() {
        let stat = diff_stat(&diff());
        assert_eq!(stat["src/main.rs"], (2, 1));
        assert_eq!(stat["README.md"], (1, 0));
    }

    #[test]
    fn it_says_what_changed_with_the_diff_only_when_chosen_and_the_note() {
        let text = compose(&[source()], "Finish the tests.");
        assert!(text.contains("## Claude Code (agent/claude-code/20261002-101500-abcdef)"));
        assert!(text.contains("2 files, 2 commits, not all committed"));
        assert!(text.contains("- M src/main.rs (+2 −1)"));
        assert!(text.contains("- A README.md (+1 −0)"));
        assert!(!text.contains("+    more();"));
        assert!(text.contains("## Note from the user\nFinish the tests."));
        let with_diff = Source {
            include_diff: true,
            ..source()
        };
        assert!(compose(&[with_diff], "").contains("+    more();"));
    }

    #[test]
    fn the_whole_text_is_the_apps() {
        // What the app's composeContext returns for the same choices.
        let app = r####"Context from other agent sessions in this workspace, shared by the user in x8ai Workspace.
Use it to continue their work; ask the user if anything is unclear.

## Claude Code (agent/claude-code/20261002-101500-abcdef)
What changed since aaaaaaaaaa: 2 files, 2 commits, not all committed.
- M src/main.rs (+2 −1)
- A README.md (+1 −0)

The diff:
```diff
diff --git a/src/main.rs b/src/main.rs
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,2 +1,3 @@
 fn main() {
-    old();
+    new();
+    more();
diff --git a/README.md b/README.md
+++ b/README.md
+# hi
```

Its terminal, last 150 lines at most:
````
$ cargo test
```
ok
````

## Note from the user
Finish the tests."####;
        let text = compose(
            &[Source {
                include_diff: true,
                output: Some("\x1b[32m$ cargo test\x1b[0m\n```\nok".to_owned()),
                ..source()
            }],
            "Finish the tests.",
        );
        assert_eq!(text, app);
    }

    #[test]
    fn a_long_diff_is_cut_and_says_so_and_the_whole_text_is_capped() {
        let big = Changes {
            diff: format!("diff --git a/x b/x\n{}", "+x\n".repeat(MAX_DIFF_CHARS)),
            ..changes()
        };
        let text = compose(
            &[Source {
                changes: Ok(big),
                include_changes: false,
                include_diff: true,
                ..source()
            }],
            "",
        );
        assert!(text.contains("The diff (truncated):"));
        assert!(text.chars().count() < MAX_DIFF_CHARS + 2_000);
        let huge = compose(&[], &"n".repeat(MAX_CONTEXT_CHARS * 2));
        assert!(huge.chars().count() < MAX_CONTEXT_CHARS + 100);
        assert!(huge.contains("(cut: too long to send at once)"));
    }

    #[test]
    fn the_terminals_last_lines_are_fenced_so_its_backticks_cannot_close_the_block() {
        let text = compose(
            &[Source {
                include_changes: false,
                output: Some("\x1b[32m$ cargo test\x1b[0m\n```\nok".to_owned()),
                ..source()
            }],
            "",
        );
        assert!(
            text.contains(
                "Its terminal, last 150 lines at most:\n````\n$ cargo test\n```\nok\n````"
            ),
            "{text}"
        );
    }

    #[test]
    fn unreadable_changes_are_said_and_sources_with_nothing_chosen_left_out() {
        let text = compose(
            &[Source {
                changes: Err("not a Git repository".to_owned()),
                ..source()
            }],
            "",
        );
        assert!(text.contains("What changed: unknown (not a Git repository)."));
        let nothing = compose(
            &[Source {
                include_changes: false,
                ..source()
            }],
            "",
        );
        assert!(!nothing.contains("## Claude Code"));
    }
}
