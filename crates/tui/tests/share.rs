//! `alike` end to end, ADR 0027: `/share` gives another space this one's launch
//! choices, and copies of its folder's MCP servers, with their saved secrets,
//! and of its folder's skills, after saying exactly what; never its trust.
//!
//! Secrets go to a file (`ALIKE_TEST_SECRETS`, debug builds only), never the
//! user's Keychain.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use common::{Alike, CTRL_G};

const LEFT: &str = "\x1b[D";
const RIGHT: &str = "\x1b[C";

fn script(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_space_gets_another_ones_launch_choices_servers_and_skills_never_its_trust() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    for folder in ["proj", "other"] {
        fs::create_dir(home.join(folder)).unwrap();
    }
    let bin = home.join("bin");
    fs::create_dir(&bin).unwrap();
    // Found on PATH, so Claude Code is installed and takes `w`.
    script(&bin.join("claude"), "#!/bin/sh\nsleep 60\n");
    script(&bin.join("echo-mcp"), "#!/bin/sh\ncat\n");
    let secrets = home.join("secrets.json");
    let mut alike = Alike::start_with(
        &home,
        &["other"],
        &[
            (
                "PATH",
                format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
            ),
            ("ALIKE_TEST_SECRETS", secrets.display().to_string()),
        ],
    );
    // "other" is a space now, with an id; then to proj.
    alike.wait_for_space("other  Untrusted");
    alike.keys(&format!("{CTRL_G}h"));
    alike.wait_for("esc  back to other");
    alike.keys("/cd proj\r");
    alike.wait_for_space("proj  Untrusted");

    // proj's own MCP server, with a secret, and its own skill.
    alike.keys(&format!("{CTRL_G}u"));
    alike.wait_for("None yet: n adds one.");
    alike.keys("n");
    alike.wait_until("the server form", |s| {
        s.contains("A new MCP server") && s.contains("enter save")
    });
    alike.keys("Echo\t\techo-mcp\t\tTOKEN\t");
    alike.keys(LEFT);
    alike.wait_for("this folder");
    alike.keys("\r");
    alike.wait_for("Echo is saved. s saves its secret(s): TOKEN.");
    alike.keys("s");
    alike.wait_until("the secret form", |s| {
        s.contains("Echo: TOKEN") && s.contains("enter save")
    });
    alike.keys("tok-123\r");
    alike.wait_for("TOKEN is saved in your Keychain.");
    alike.keys(&format!("{CTRL_G}k"));
    alike.wait_for(" CATALOG");
    alike.keys("n");
    alike.wait_until("the skill form", |s| {
        s.contains("A new skill") && s.contains("enter save")
    });
    alike.keys("Zebra rule\tWrite a failing test first.\t");
    alike.keys(RIGHT);
    alike.wait_for("this folder");
    alike.keys("\r");
    alike.wait_for("The skill Zebra rule is saved.");

    // A launch choice: Claude Code's next session starts workers.
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("NEW SESSION");
    // Home, as g offers to set Git up in a plain folder (ADR 0030).
    alike.keys("\x1b[Hw");
    alike.wait_for("→ workers");

    // /share other: everything ticked, then exactly what goes.
    alike.keys(&format!("{CTRL_G}h"));
    alike.wait_for("esc  back to proj");
    alike.keys("/share other\r");
    // The whole list, not just its title: the screen is drawn a part at a time.
    let screen = alike.wait_until("what goes", |s| {
        s.contains("What goes to “other”?") && s.contains("Skill Zebra rule")
    });
    assert!(screen.contains("Launch choices"), "{screen}");
    assert!(screen.contains("MCP server Echo"), "{screen}");
    assert!(screen.contains("Skill Zebra rule"), "{screen}");
    alike.keys("\r");
    let screen = alike.wait_until("the question", |s| {
        s.contains("Give “other” these?") && s.contains("y give")
    });
    assert!(
        screen.contains("A copy of the MCP server Echo (stdio)"),
        "{screen}"
    );
    assert!(screen.contains("copied too: TOKEN"), "{screen}");
    assert!(
        screen.contains("A copy of the skill Zebra rule"),
        "{screen}"
    );
    assert!(
        !screen.contains("tok-123"),
        "a secret is never shown: {screen}"
    );
    alike.keys("y");
    alike.wait_for("now has");

    // Copies of its own, the secret with it.
    let data = home.join(".alike-data");
    let servers = fs::read_to_string(data.join("mcp-servers.json")).unwrap();
    assert!(servers.contains("\"echo-2\""), "{servers}");
    assert!(
        servers.contains(&home.join("other").display().to_string()),
        "{servers}"
    );
    let saved = fs::read_to_string(&secrets).unwrap();
    assert!(saved.contains("echo-2/TOKEN"), "{saved}");
    let skills = fs::read_to_string(data.join("skills.json")).unwrap();
    assert!(skills.contains("zebra-rule-2"), "{skills}");

    // In other: the launch choice, and still not trusted.
    alike.keys("\x1b");
    alike.wait_for_space("proj");
    alike.keys(&format!("{CTRL_G}h"));
    alike.wait_for("esc  back to proj");
    alike.keys("/cd other\r");
    alike.wait_for_space("other  Untrusted");
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("→ workers");

    // Nothing runs, so it quits without asking.
    alike.keys(&format!("{CTRL_G}q"));
    assert_eq!(alike.wait_for_exit().code, 0);
}
