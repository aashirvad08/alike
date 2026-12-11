//! `alike` end to end, step 2: split panes and tabs, the file list, the user's
//! editor, and the mouse; rows of panes shared out evenly, and tiled.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use common::{Alike, CTRL_G};

const LEFT: &str = "\x1b[D";

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn tabs_panes_files_and_the_editor() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let proj = home.join("proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("notes.txt"), "hello\n").unwrap();
    fs::write(proj.join("src/main.rs"), "fn main() {}\n").unwrap();
    // A stand-in editor that says what it opened and waits for Enter, and a
    // stand-in pbcopy, so the user's clipboard is left alone.
    let bin = home.join("bin");
    fs::create_dir(&bin).unwrap();
    script(
        &bin.join("edit"),
        "#!/bin/sh\nprintf 'EDITING:%s\\n' \"$(basename \"$1\")\"\nIFS= read -r line\n",
    );
    script(
        &bin.join("pbcopy"),
        "#!/bin/sh\ncat > \"$HOME/copied.txt\"\n",
    );
    let mut alike = Alike::start_with(
        &home,
        &["proj"],
        &[
            ("EDITOR", bin.join("edit").display().to_string()),
            (
                "PATH",
                format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
            ),
        ],
    );
    alike.wait_for_space("proj  Untrusted");

    // Ctrl-g |: a shell to the right, which gets the keys.
    alike.keys(&format!("{CTRL_G}|"));
    alike.wait_until("two panes", |s| s.matches("─ sh ").count() == 2);
    alike.keys("echo \"right:$((1 + 1))\"\r");
    alike.wait_for("right:2");
    assert!(alike.find("right:2").unwrap().0 > 50);

    // Ctrl-g ←: the pane to the left.
    alike.keys(&format!("{CTRL_G}{LEFT}"));
    alike.keys("echo \"left:$((2 + 2))\"\r");
    alike.wait_for("left:4");
    assert!(alike.find("left:4").unwrap().0 < 50);

    // A click gives a pane the keys.
    alike.click(80, 15);
    alike.keys("echo \"clicked:$((3 + 3))\"\r");
    alike.wait_for("clicked:6");
    assert!(alike.find("clicked:6").unwrap().0 > 50);

    // Dragging the line between them resizes both: the left one is now 30
    // columns wide, under its title row.
    alike.drag((50, 15), (30, 15));
    alike.click(10, 15);
    std::thread::sleep(Duration::from_millis(300));
    alike.keys("stty size\r");
    alike.wait_for("27 30");

    // Ctrl-g t: a new tab; Ctrl-g 1: back to the first.
    alike.keys(&format!("{CTRL_G}t"));
    alike.wait_for(" 2 sh ");
    alike.keys("echo \"tab:$((6 * 7))\"\r");
    alike.wait_for("tab:42");
    alike.keys(&format!("{CTRL_G}1"));
    let screen = alike.wait_for("left:4");
    assert!(!screen.contains("tab:42"), "{screen}");
    alike.keys(&format!("{CTRL_G}2"));
    alike.wait_for("tab:42");

    // Ctrl-g f: the file list; Enter on a file opens it in $EDITOR, in a tab
    // of its own, which closes when the editor ends well.
    alike.keys(&format!("{CTRL_G}f"));
    let screen = alike.wait_for(" PROJ");
    assert!(screen.contains("▸ src"), "{screen}");
    assert!(screen.contains("notes.txt"), "{screen}");
    alike.keys("j\r");
    let screen = alike.wait_for("EDITING:notes.txt");
    assert!(screen.contains(" 3 notes.txt "), "{screen}");
    alike.keys("\r");
    alike.wait_until("the editor's tab closed", |s| !s.contains(" 3 notes.txt "));
    alike.wait_for("tab:42");

    // Dragging over text selects it, and letting go copies it.
    alike.keys("printf 'CO%sME\\n' PY\r");
    alike.wait_for("COPYME");
    let (col, row) = alike.find("COPYME").unwrap();
    alike.drag((col, row), (col + 5, row));
    alike.wait_for("Copied 6 characters.");
    assert_eq!(
        fs::read_to_string(home.join("copied.txt")).unwrap(),
        "COPYME"
    );

    // The wheel scrolls back, and forward again.
    alike.keys("seq 1 200; echo \"done:$((5 * 5))\"\r");
    alike.wait_for("done:25");
    alike.wheel(60, 15, true);
    alike.wheel(60, 15, true);
    alike.wait_for("Scrolled back 6 lines");
    alike.wheel(60, 15, false);
    alike.wheel(60, 15, false);
    alike.wait_until("back at the bottom", |s| !s.contains("Scrolled back"));

    // Ctrl-g ?: every key; any key closes it.
    alike.keys(&format!("{CTRL_G}?"));
    alike.wait_for("Keys, after ctrl-g");
    alike.keys("x");
    alike.wait_until("the keys closed", |s| !s.contains("Keys, after ctrl-g"));

    alike.keys(&format!("{CTRL_G}q"));
    assert_eq!(alike.wait_for_exit().code, 0);
}

#[test]
fn splits_share_the_row_and_tile_into_a_grid() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    fs::create_dir(home.join("proj")).unwrap();
    let mut alike = Alike::start(&home, &["proj"]);
    alike.wait_for_space("proj  Untrusted");

    // Splitting the newest pane each time: four panes of a quarter each, not
    // a half, a quarter, an eighth.
    for panes in 2..=4 {
        alike.keys(&format!("{CTRL_G}|"));
        alike.wait_until("another pane", |s| s.matches("─ sh ").count() == panes);
    }
    alike.keys("stty size\r");
    alike.wait_for("27 24");

    // A fifth would be too narrow: it is refused, and the other way named.
    alike.keys(&format!("{CTRL_G}|"));
    let screen = alike.wait_for("Too narrow to split side by side: Ctrl-g - splits below.");
    assert_eq!(screen.matches("─ sh ").count(), 4, "{screen}");

    // Ctrl-g =: two rows of two; the focused pane is the last.
    alike.keys(&format!("{CTRL_G}="));
    alike.wait_until("a grid", |s| {
        s.lines()
            .filter(|line| line.matches("─ sh ").count() == 2)
            .count()
            == 2
    });
    std::thread::sleep(Duration::from_millis(300));
    alike.keys("stty size\r");
    alike.wait_for("13 49");

    alike.keys(&format!("{CTRL_G}q"));
    assert_eq!(alike.wait_for_exit().code, 0);
}
