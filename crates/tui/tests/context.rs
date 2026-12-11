//! `alike` end to end, ADR 0027: context from one agent's session, composed in
//! the Agents panel (`x`), shown, and pasted into another agent's input, never
//! submitted; `/get` on the Welcome finds sessions by name.
//!
//! The agents are a Python script named `claude`. The first one started works:
//! it prints lines and makes a file in its worktree. The next one receives: it
//! turns bracketed paste on and prints every line it is given.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Alike, CTRL_G};

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// The test's own python3, by its absolute path, for the stand-in agent.
fn python() -> PathBuf {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .map(|dir| Path::new(dir).join("python3"))
        .find(|p| p.is_file())
        .expect("python3 on PATH")
}

const AGENT: &str = r#"
import os, sys, termios
first = os.path.join(os.environ["HOME"], "first-agent")
if not os.path.exists(first):
    open(first, "w").close()
    with open("parser.txt", "w") as made:
        made.write("parse\n")
    print("SOURCE-LINE-ONE", flush=True)
    print("SOURCE-LINE-TWO", flush=True)
    sys.stdin.readline()
    sys.exit(0)
attrs = termios.tcgetattr(0)
attrs[3] &= ~termios.ECHO
termios.tcsetattr(0, termios.TCSANOW, attrs)
sys.stdout.write("\x1b[?2004h")
print("RECEIVER-READY", flush=True)
for line in sys.stdin:
    line = line.replace("\x1b[200~", "").replace("\x1b[201~", "").rstrip("\n")
    print("GOT:%s" % line, flush=True)
"#;

#[test]
fn context_from_one_agent_is_pasted_into_another_never_submitted() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let proj = home.join("proj");
    fs::create_dir(&proj).unwrap();
    fs::write(proj.join("README.md"), "hello\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "."]);
    git(&proj, &["commit", "-qm", "first"]);
    let bin = home.join("bin");
    fs::create_dir(&bin).unwrap();
    script(
        &bin.join("claude"),
        &format!("#!{}\n{AGENT}", python().display()),
    );
    let mut alike = Alike::start_with(
        &home,
        &["proj"],
        &[
            (
                "PATH",
                format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
            ),
            ("GIT_CONFIG_GLOBAL", "/dev/null".to_owned()),
            (
                "ALIKE_TEST_SECRETS",
                home.join("secrets.json").display().to_string(),
            ),
        ],
    );
    alike.wait_for_space("proj  Untrusted");

    // Two sessions of the same agent: the first works, the second receives.
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("NEW SESSION");
    alike.keys("g\r");
    alike.wait_until("trust asked", |s| s.contains("y trust"));
    alike.keys("y");
    alike.wait_until("the approval", |s| s.contains("y allow"));
    alike.keys("y");
    alike.wait_for("SOURCE-LINE-TWO");
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("NEW SESSION");
    alike.keys("g\r");
    alike.wait_for("RECEIVER-READY");

    // /get on the Welcome finds sessions by name: two are "claude".
    alike.keys(&format!("{CTRL_G}h"));
    alike.wait_for("Type a command");
    alike.keys("/get claude\r");
    alike.wait_for("Several sessions are");
    // Back to the space, before the next keys: ESC then Ctrl-g at once would
    // read as one key, with Alt.
    alike.keys("\x1b");
    alike.wait_for("RECEIVER-READY");

    // x on the newest session: context for it, from the other.
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("NEW SESSION");
    alike.keys("G");
    alike.wait_for("x X context");
    alike.keys("x");
    alike.wait_for("Context for Claude Code");
    alike.keys("\r");
    alike.wait_for("What of each?");
    alike.keys("\r");
    alike.wait_for("A note with it");
    alike.keys("Finish the tests\r");
    let screen = alike.wait_until("the text, before it goes", |s| s.contains("y send"));
    assert!(screen.contains("Send this to Claude Code"), "{screen}");
    assert!(screen.contains("Nothing is submitted"), "{screen}");
    assert!(
        !screen.contains("GOT:"),
        "nothing is sent before y: {screen}"
    );
    alike.keys("y");

    // In the receiver's input: what the first one changed and showed, and the
    // note, all but its last line, which waits for Enter.
    let screen = alike.wait_for("GOT:## Note from the user");
    assert!(screen.contains("GOT:- ? parser.txt"), "{screen}");
    assert!(screen.contains("GOT:SOURCE-LINE-ONE"), "{screen}");
    assert!(!screen.contains("GOT:Finish the tests"), "{screen}");
    alike.keys("\r");
    alike.wait_for("GOT:Finish the tests");

    alike.keys(&format!("{CTRL_G}q"));
    alike.wait_until("quit asked", |s| s.contains("y quit"));
    alike.keys("y");
    assert_eq!(alike.wait_for_exit().code, 0);
}
