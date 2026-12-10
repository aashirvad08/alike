//! A worker's task, given to its agent as its first prompt (ADR 0026): one
//! argument, before every other the app adds, never read as a command or an
//! option.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use alike_agents::adapter::{
    AgentSkill, ConfigureError, MAX_TASK, attach_first_prompt, attach_mcp, attach_skills,
    check_task, first_prompt_support,
};
use alike_agents::{LaunchPlan, builtin, plan};
use alike_core::id::IntegrationId;
use alike_core::skill::SkillRef;

struct Machine {
    _temp: tempfile::TempDir,
    root: PathBuf,
}

fn machine() -> Machine {
    let temp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(temp.path()).unwrap();
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(root.join("project")).unwrap();
    for program in ["claude", "opencode", "codex"] {
        fs::write(bin.join(program), "#!/bin/sh\n").unwrap();
        fs::set_permissions(bin.join(program), fs::Permissions::from_mode(0o755)).unwrap();
    }
    Machine { _temp: temp, root }
}

impl Machine {
    fn plan(&self, agent: &str) -> LaunchPlan {
        let definition = builtin()
            .into_iter()
            .find(|a| a.id.as_str() == agent)
            .unwrap();
        let env = vec![(
            "PATH".to_owned(),
            format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
        )];
        plan(&definition, &env, &self.root.join("project")).unwrap()
    }
}

#[test]
fn claude_code_and_codex_take_the_task_before_every_other_argument() {
    let m = machine();
    let task = "Write the parser's tests.\nRun them.";
    for agent in ["claude-code", "codex"] {
        assert!(first_prompt_support(agent).is_ok(), "{agent}");
        let before = m.plan(agent);
        let started = attach_first_prompt(before.clone(), task).unwrap();
        assert_eq!(started.extra_args, [task], "{agent}");
        assert_eq!(started.args, before.args, "the approved arguments stay");
    }

    // Before what the app adds later, so `--mcp-config <configs...>`, which
    // takes every value after it, cannot take the task too.
    let skill = AgentSkill {
        reference: SkillRef {
            id: IntegrationId::new("tests-first").unwrap(),
            version: 1,
            fingerprint: "0123456789abcdef".into(),
        },
        name: "Tests first".into(),
        instructions: "Write a failing test first.".into(),
    };
    let plan = attach_skills(m.plan("claude-code"), &[skill]).unwrap();
    let plan = attach_mcp(plan, &[alike_core::mcp::McpTransportKind::Stdio], &[]).unwrap();
    let started = attach_first_prompt(plan, task).unwrap();
    assert_eq!(started.extra_args[0], task);
    assert_eq!(started.extra_args[1], "--append-system-prompt");
}

#[test]
fn opencode_has_no_documented_first_prompt_and_is_refused() {
    let m = machine();
    assert!(first_prompt_support("opencode").is_err());
    assert!(matches!(
        attach_first_prompt(m.plan("opencode"), "Write the tests."),
        Err(ConfigureError::FirstPrompt { .. })
    ));
}

#[test]
fn a_task_is_never_read_as_a_command_or_an_option() {
    let m = machine();
    for bad in [
        "",
        "   ",
        "update",
        "login",
        "--dangerously-skip-permissions do it",
        "-p write the tests",
        "write\u{1b}[2J the tests",
        "write the tests\r",
    ] {
        assert!(check_task(bad).is_err(), "{bad:?}");
        assert!(
            attach_first_prompt(m.plan("claude-code"), bad).is_err(),
            "{bad:?}"
        );
    }
    assert!(check_task(&format!("a {}", "x".repeat(MAX_TASK))).is_err());
    assert!(check_task("Fix the bug\tin parse.rs").is_ok());
    assert!(check_task(" -x is fine after a space").is_ok());
}
