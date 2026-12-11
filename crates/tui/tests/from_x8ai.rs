//! `alike` end to end, ADR 0029: the first start after x8ai became alike moves
//! what x8ai left, and nothing while x8ai still runs, which `alike --stop`
//! stops.

mod common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use common::Alike;

/// The data folder of the app with bundle identifier `identifier`, in `home`.
fn data_folder(home: &Path, identifier: &str) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support").join(identifier)
    } else {
        home.join(".local/share").join(identifier)
    }
}

/// `ALIKE_DATA_DIR` empty, as if unset, so that what x8ai left in this home
/// moves; keys in a file instead of the Keychain.
fn env(home: &Path) -> [(&'static str, String); 2] {
    [
        ("ALIKE_DATA_DIR", String::new()),
        (
            "ALIKE_TEST_SECRETS",
            home.join("secrets.json").display().to_string(),
        ),
    ]
}

#[test]
fn the_first_start_moves_what_x8ai_left() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let x8ai_data = data_folder(&home, "com.x8ai.workspace");
    fs::create_dir_all(&x8ai_data).unwrap();
    fs::write(x8ai_data.join("notes.txt"), "from x8ai\n").unwrap();
    fs::write(
        home.join("secrets.json"),
        r#"{"com.x8ai.workspace.providers/anthropic": "sk-ant-test-invalid"}"#,
    )
    .unwrap();
    fs::create_dir_all(home.join(".x8ai/server")).unwrap();
    fs::write(home.join(".x8ai/server/log"), "it ran\n").unwrap();

    let mut alike = Alike::start_with(&home, &[], &env(&home));
    alike.wait_for("Type a command");

    let alike_data = data_folder(&home, "com.alike.workspace");
    assert_eq!(
        fs::read_to_string(alike_data.join("notes.txt")).unwrap(),
        "from x8ai\n"
    );
    assert!(!x8ai_data.exists());
    assert!(!home.join(".x8ai").exists());
    let secrets = fs::read_to_string(home.join("secrets.json")).unwrap();
    assert!(
        secrets.contains(r#""com.alike.workspace.providers/anthropic": "sk-ant-test-invalid""#),
        "{secrets}"
    );
    assert!(!secrets.contains("x8ai"), "{secrets}");

    // What moved is in the terminal, under where alike drew.
    alike.keys("/quit\r");
    assert_eq!(alike.wait_for_exit().code, 0);
    let screen = alike.screen();
    assert!(screen.contains("x8ai is now alike"), "{screen}");
    assert!(
        screen.contains("spaces, trust, approvals and settings"),
        "{screen}"
    );
    assert!(screen.contains("1 key in the Keychain"), "{screen}");
}

#[test]
fn what_could_not_move_is_said_once_before_alike_goes_on() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let x8ai_data = data_folder(&home, "com.x8ai.workspace");
    let alike_data = data_folder(&home, "com.alike.workspace");
    for (folder, whose) in [(&x8ai_data, "x8ai's"), (&alike_data, "alike's")] {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("notes.txt"), whose).unwrap();
    }
    // Something that can move, beside what cannot.
    fs::create_dir_all(home.join(".config/x8ai-lazyvim")).unwrap();

    let mut alike = Alike::start_with(&home, &[], &env(&home));
    let screen = alike.wait_for("Press Enter to go on.");
    assert!(screen.contains("Left where it was:"), "{screen}");
    assert!(screen.contains("alike has its own already"), "{screen}");
    alike.keys("\r");
    alike.wait_for("Type a command");
    assert_eq!(
        fs::read_to_string(x8ai_data.join("notes.txt")).unwrap(),
        "x8ai's"
    );
    assert_eq!(
        fs::read_to_string(alike_data.join("notes.txt")).unwrap(),
        "alike's"
    );
    assert!(home.join(".config/alike-lazyvim").is_dir());
    alike.keys("/quit\r");
    assert_eq!(alike.wait_for_exit().code, 0);

    // What is left cannot move: the next start does not say it again.
    let mut again = Alike::start_with(&home, &[], &env(&home));
    let screen = again.wait_for("Type a command");
    assert!(!screen.contains("x8ai"), "{screen}");
}

/// x8ai's background process, as far as alike can tell: a process holding the
/// lock in `~/.x8ai/server`, with its id beside it.
fn x8ai_running(home: &Path) -> Child {
    let server = home.join(".x8ai/server");
    fs::create_dir_all(&server).unwrap();
    let mut x8ai = Command::new("perl")
        .args([
            "-e",
            "use Fcntl qw(:flock); open(my $f, '>>', $ARGV[0]) or die; \
             flock($f, LOCK_EX) or die; $| = 1; print qq(locked\\n); sleep 30",
        ])
        .arg(server.join("lock"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(x8ai.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "locked\n");
    fs::write(server.join("pid"), x8ai.id().to_string()).unwrap();
    x8ai
}

#[test]
fn nothing_moves_while_x8ai_runs_and_alike_stop_stops_it() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let x8ai_data = data_folder(&home, "com.x8ai.workspace");
    fs::create_dir_all(&x8ai_data).unwrap();
    let mut x8ai = x8ai_running(&home);

    let mut alike = Alike::start_with(&home, &[], &env(&home));
    alike.wait_for("is still running in the background");
    assert_ne!(alike.wait_for_exit().code, 0);
    assert!(x8ai_data.is_dir(), "nothing moves while x8ai runs");

    let stop = Command::new(env!("CARGO_BIN_EXE_alike"))
        .arg("--stop")
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert!(
        stop.status.success(),
        "{}",
        String::from_utf8_lossy(&stop.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&stop.stdout),
        "x8ai, as alike was called before, is stopped: its shells and agents have ended.\n"
    );
    assert_eq!(x8ai.wait().unwrap().signal(), Some(libc_sigterm()));

    // Now it moves.
    let mut alike = Alike::start_with(&home, &[], &env(&home));
    alike.wait_for("Type a command");
    assert!(!x8ai_data.exists());
    assert!(data_folder(&home, "com.alike.workspace").is_dir());
}

fn libc_sigterm() -> i32 {
    nix::sys::signal::Signal::SIGTERM as i32
}
