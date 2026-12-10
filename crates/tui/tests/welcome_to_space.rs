//! `alike` end to end, step 1: the Welcome screen, spaces and their shells.

mod common;

use std::time::Duration;

use common::{Alike, CTRL_G};

#[test]
fn welcome_new_space_shell_and_back() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let mut alike = Alike::start(&home, &[]);

    // WELCOME, SIR, drawn in lines: W's foot and R's middle.
    let screen = alike.wait_for("Type a command");
    assert!(
        screen.contains("└─┴─┘") && screen.contains("┣━┳┛"),
        "{screen}"
    );
    // Nothing opened yet: Esc goes to the workspace with no folder.
    assert!(screen.contains("Home  no folder open"), "{screen}");

    // `/new` makes the space and opens its shell, in its folder, with its id.
    alike.keys("/new demo\r");
    let screen = alike.wait_for_space("demo  Untrusted");
    assert!(screen.contains(" alike demo   1 sh "), "{screen}");
    alike.keys("echo \"in:$(pwd):$ALIKE_SPACE:$((40 + 2))\"\r");
    let screen = alike.wait_for(":42");
    let demo = home.join("Workspaces/demo");
    assert!(
        screen.contains(&format!("in:{}:ws-", demo.display())),
        "{screen}"
    );

    // Ctrl-g h: the Welcome over the space, which keeps running.
    alike.keys(&format!("{CTRL_G}h"));
    let screen = alike.wait_for("Space  demo  ws-");
    assert!(screen.contains("not trusted"), "{screen}");
    assert!(screen.contains("demo  Untrusted"), "{screen}");

    // `/home`: the workspace with no folder, a shell in the home folder.
    alike.keys("/home\r");
    alike.wait_until("the home space", |s| {
        s.starts_with(" alike ") && s.contains("no folder")
    });
    alike.keys("echo \"home:$(pwd):$((6 * 7))\"\r");
    alike.wait_for(&format!("home:{}:42", home.display()));

    // Back to demo by its name: its shell is as it was left.
    alike.keys(&format!("{CTRL_G}h"));
    alike.wait_for("Home  no folder open");
    alike.keys("/cd dem\r");
    let screen = alike.wait_for(" alike demo ");
    assert!(screen.contains("in:"), "{screen}");

    // A folder that is not there is explained, not opened.
    alike.keys(&format!("{CTRL_G}h"));
    alike.wait_for("Space  demo");
    alike.keys("/cd ~/nowhere\r");
    alike.wait_for("There is no folder ~/nowhere.");

    // Quitting with a program running asks first.
    alike.keys("\x1b");
    alike.wait_for(" alike demo ");
    alike.keys("sleep 60\r");
    // Give the shell a moment to start the job in the foreground.
    std::thread::sleep(Duration::from_millis(500));
    alike.keys(&format!("{CTRL_G}q"));
    let screen = alike.wait_for("Quit alike?");
    assert!(screen.contains("Still running: demo (sh)"), "{screen}");
    alike.keys("y");
    let exit = alike.wait_for_exit();
    assert_eq!(exit.code, 0, "{exit:?}");

    // The space is remembered where the app keeps its recent spaces.
    let recent = std::fs::read_to_string(home.join(".alike-data/recent-workspaces.json")).unwrap();
    assert!(recent.contains(&demo.display().to_string()), "{recent}");
}

#[test]
fn a_folder_given_on_the_command_line_opens_at_once() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    std::fs::create_dir(home.join("app")).unwrap();
    let mut alike = Alike::start(&home, &["app"]);
    alike.wait_for_space("app  Untrusted");
    alike.keys("echo \"at:$(pwd)\"\r");
    alike.wait_for(&format!("at:{}", home.join("app").display()));
    // The shell ends well: its pane closes, and with the last one gone the
    // Welcome says so; Esc starts a new shell.
    alike.keys("exit\r");
    alike.wait_for("app has no terminal open. Press Esc to start a new one.");
    alike.keys("\x1b");
    alike.wait_for_space("app  Untrusted");
    alike.keys("echo \"again:$((1 + 1))\"\r");
    alike.wait_for("again:2");
    alike.keys(&format!("{CTRL_G}q"));
    assert_eq!(alike.wait_for_exit().code, 0);
}
