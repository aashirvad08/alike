//! `x8ai` end to end, ADR 0027: `/share` gives another space this one's launch
//! choices, and copies of its folder's MCP servers, with their saved secrets,
//! and of its folder's skills, after saying exactly what; never its trust.
//!
//! Secrets go to a file (`X8AI_TEST_SECRETS`, debug builds only), never the
//! user's Keychain.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use common::{CTRL_G, X8ai};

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
    let mut x8ai = X8ai::start_with(
        &home,
        &["other"],
        &[
            (
                "PATH",
                format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
            ),
            ("X8AI_TEST_SECRETS", secrets.display().to_string()),
        ],
    );
    // "other" is a space now, with an id; then to proj.
    x8ai.wait_for_space("other  Untrusted");
    x8ai.keys(&format!("{CTRL_G}h"));
    x8ai.wait_for("esc  back to other");
    x8ai.keys("/cd proj\r");
    x8ai.wait_for_space("proj  Untrusted");

    // proj's own MCP server, with a secret, and its own skill.
    x8ai.keys(&format!("{CTRL_G}u"));
    x8ai.wait_for("None yet: n adds one.");
    x8ai.keys("n");
    x8ai.wait_until("the server form", |s| {
        s.contains("A new MCP server") && s.contains("enter save")
    });
    x8ai.keys("Echo\t\techo-mcp\t\tTOKEN\t");
    x8ai.keys(LEFT);
    x8ai.wait_for("this folder");
    x8ai.keys("\r");
    x8ai.wait_for("Echo is saved. s saves its secret(s): TOKEN.");
    x8ai.keys("s");
    x8ai.wait_until("the secret form", |s| {
        s.contains("Echo: TOKEN") && s.contains("enter save")
    });
    x8ai.keys("tok-123\r");
    x8ai.wait_for("TOKEN is saved in your Keychain.");
    x8ai.keys(&format!("{CTRL_G}k"));
    x8ai.wait_for(" CATALOG");
    x8ai.keys("n");
    x8ai.wait_until("the skill form", |s| {
        s.contains("A new skill") && s.contains("enter save")
    });
    x8ai.keys("Zebra rule\tWrite a failing test first.\t");
    x8ai.keys(RIGHT);
    x8ai.wait_for("this folder");
    x8ai.keys("\r");
    x8ai.wait_for("The skill Zebra rule is saved.");

    // A launch choice: Claude Code's next session starts workers.
    x8ai.keys(&format!("{CTRL_G}a"));
    x8ai.wait_for("NEW SESSION");
    x8ai.keys("gw");
    x8ai.wait_for("→ workers");

    // /share other: everything ticked, then exactly what goes.
    x8ai.keys(&format!("{CTRL_G}h"));
    x8ai.wait_for("esc  back to proj");
    x8ai.keys("/share other\r");
    // The whole list, not just its title: the screen is drawn a part at a time.
    let screen = x8ai.wait_until("what goes", |s| {
        s.contains("What goes to “other”?") && s.contains("Skill Zebra rule")
    });
    assert!(screen.contains("Launch choices"), "{screen}");
    assert!(screen.contains("MCP server Echo"), "{screen}");
    assert!(screen.contains("Skill Zebra rule"), "{screen}");
    x8ai.keys("\r");
    let screen = x8ai.wait_until("the question", |s| {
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
    x8ai.keys("y");
    x8ai.wait_for("now has");

    // Copies of its own, the secret with it.
    let data = home.join(".x8ai-data");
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
    x8ai.keys("\x1b");
    x8ai.wait_for_space("proj");
    x8ai.keys(&format!("{CTRL_G}h"));
    x8ai.wait_for("esc  back to proj");
    x8ai.keys("/cd other\r");
    x8ai.wait_for_space("other  Untrusted");
    x8ai.keys(&format!("{CTRL_G}a"));
    x8ai.wait_for("→ workers");

    // Nothing runs, so it quits without asking.
    x8ai.keys(&format!("{CTRL_G}q"));
    assert_eq!(x8ai.wait_for_exit().code, 0);
}
