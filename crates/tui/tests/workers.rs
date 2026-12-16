//! `alike` end to end, ADR 0026: an agent launched with `w` gets `alike`'s own
//! MCP server, after the approval says so. Its `list_agents` tool answers
//! which agents it may start in the folder, and `spawn_agent` starts workers
//! beside it, each on its task. Without `w`, a session gets no such server.
//!
//! The agent is a Python script named `claude` that does what Claude Code does
//! with `--mcp-config`: it starts the bridge and speaks MCP through it. Started
//! with a first prompt, it is a worker, and prints its task.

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

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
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

/// Prints the MCP servers it was given and, for `alike`, what its tools say.
const AGENT: &str = r#"
import json, os, subprocess, sys
args = sys.argv[1:]
if args and not args[0].startswith("-"):
    with open("parser.txt", "w") as made:
        made.write("parse\n")
    print("WORKER-TASK:%s" % args[0], flush=True)
    print("WORKER-MCP:%s" % ("--mcp-config" in args), flush=True)
    sys.stdin.readline()
    sys.exit(0)
config = args[args.index("--mcp-config") + 1] if "--mcp-config" in args else None
servers = json.loads(config)["mcpServers"] if config else {}
print("SERVERS:%s" % (",".join(sorted(servers)) or "none"), flush=True)
if "alike" in servers:
    server = servers["alike"]
    bridge = subprocess.Popen([server["command"]] + server["args"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    def ask(message):
        bridge.stdin.write((json.dumps(message) + "\n").encode())
        bridge.stdin.flush()
        if "id" in message:
            return json.loads(bridge.stdout.readline())
    hello = ask({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "fake", "version": "1"}}})
    print("HELLO:%s" % hello["result"]["serverInfo"]["name"], flush=True)
    ask({"jsonrpc": "2.0", "method": "notifications/initialized"})
    tools = ask({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
    print("TOOLS:%s" % ",".join(t["name"] for t in tools["result"]["tools"]), flush=True)
    called = ask({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "list_agents", "arguments": {}}})
    answer = json.loads(called["result"]["content"][0]["text"])
    print("CAN:%s" % ",".join(a["agent"] for a in answer["canStart"]), flush=True)
    print("CANNOT:%s" % ",".join(a["agent"] for a in answer["cannotStart"]), flush=True)
    codex = [a["why"] for a in answer["cannotStart"] if a["agent"] == "codex"]
    print("CODEX:%s" % codex[0][:50], flush=True)
    mode = os.environ.get("FAKE_SPAWN")
    def call(id, name, arguments):
        result = ask({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})["result"]
        return result["isError"], result["content"][0]["text"]
    if mode == "watch":
        import time
        failed, text = call(4, "spawn_agent", {"agent": "claude-code", "task": "Write parser"})
        print("SPAWNED:%s" % json.loads(text)["worker"], flush=True)
        failed, text = call(5, "wait_for_agents", {"seconds": 20})
        answer = json.loads(text)
        print("WAITED:%s:%s" % (answer["timedOut"], ",".join("%d=%s" % (w["worker"], w["state"]) for w in answer["workers"])), flush=True)
        failed, text = call(6, "read_agent", {"worker": 1})
        print("READ:%s" % ("WORKER-TASK:Write parser" in text), flush=True)
        failed, text = call(7, "agent_changes", {"worker": 1})
        print("CHANGES:%s" % ("parser.txt" in text and "Branch: agent/claude-code/" in text), flush=True)
        failed, text = call(8, "read_agent", {"worker": 9})
        print("NO-WORKER:%s" % failed, flush=True)
        failed, text = call(9, "stop_agent", {"worker": 1})
        print("STOPPED:%s" % (not failed), flush=True)
        for _ in range(40):
            _, text = call(10, "list_agents", {})
            state = json.loads(text)["workers"][0]["state"]
            if state.split()[0] in ("ended", "exited"):
                break
            time.sleep(0.25)
        print("AFTER:%s" % state.split()[0], flush=True)
    if mode == "1":
        failed, _ = call(4, "spawn_agent", {"agent": "claude-code", "task": "-x not a task"})
        print("DASH-REFUSED:%s" % failed, flush=True)
        failed, _ = call(5, "spawn_agent", {"agent": "codex", "task": "Write the tests"})
        print("CODEX-REFUSED:%s" % failed, flush=True)
        failed, text = call(6, "spawn_agent", {"agent": "claude-code", "task": "Write parser", "label": "parser"})
        worker = json.loads(text)
        print("SPAWNED:%s:%s" % (worker["worker"], worker["branch"].split("/")[1]), flush=True)
        failed, text = call(7, "spawn_agent", {"agent": "claude-code", "task": "Write docs"})
        print("SPAWNED:%s" % json.loads(text)["worker"], flush=True)
        _, text = call(8, "list_agents", {})
        workers = json.loads(text)["workers"]
        print("WORKERS:%s" % ",".join("%d=%s" % (w["worker"], w["state"]) for w in workers), flush=True)
    if mode == "many":
        started = []
        for n in range(1, 8):
            failed, text = call(10 + n, "spawn_agent", {"agent": "claude-code", "task": "Task %d" % n})
            if failed:
                print("LIMIT:%s" % ("the most at a time" in text), flush=True)
            else:
                started.append(str(json.loads(text)["worker"]))
        print("STARTED:%s" % ",".join(started), flush=True)
    bridge.stdin.close()
    bridge.wait()
print("FAKE-CLAUDE-DONE", flush=True)
sys.stdin.readline()
"#;

/// `alike` in a Git repository `proj`, with the stand-in agent on `PATH`;
/// `spawn` says what it does with the tools: nothing (`""`), start workers
/// (`"1"`), start one and watch it (`"watch"`), or start seven (`"many"`).
struct Trial {
    // Fields drop in this order: `alike` stops its server while the home
    // that holds its process id is still there, even when a test fails.
    alike: Alike,
    sockets: tempfile::TempDir,
    home: PathBuf,
    _temp: tempfile::TempDir,
}

fn trial(spawn: &str) -> Trial {
    trial_with(spawn, true)
}

/// In a Git repository with a commit, or a plain folder.
fn trial_with(spawn: &str, repository: bool) -> Trial {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let proj = home.join("proj");
    fs::create_dir(&proj).unwrap();
    fs::write(proj.join("README.md"), "hello\n").unwrap();
    if repository {
        git(&proj, &["init", "-q"]);
        git(&proj, &["add", "."]);
        git(&proj, &["commit", "-qm", "first"]);
    }

    let bin = home.join("bin");
    fs::create_dir(&bin).unwrap();
    script(
        &bin.join("claude"),
        &format!("#!{}\n{AGENT}", python().display()),
    );
    // A short folder for the MCP sockets: the temporary home is too long for
    // a socket's path.
    let sockets = tempfile::Builder::new()
        .prefix("al")
        .tempdir_in("/tmp")
        .unwrap();
    let mut env = vec![
        (
            "PATH",
            format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
        ),
        ("GIT_CONFIG_GLOBAL", "/dev/null".to_owned()),
        (
            "ALIKE_TEST_SECRETS",
            home.join("secrets.json").display().to_string(),
        ),
        (
            "ALIKE_TEST_MCP_SOCKETS",
            sockets.path().join("s").display().to_string(),
        ),
    ];
    if !spawn.is_empty() {
        env.push(("FAKE_SPAWN", spawn.to_owned()));
        // A worker is waiting once its screen is still this long.
        env.push(("ALIKE_TEST_QUIET_MS", "1500".to_owned()));
    }
    let mut alike = Alike::start_with(&home, &["proj"], &env);
    alike.wait_for_space("proj  Untrusted");
    Trial {
        _temp: temp,
        home,
        sockets,
        alike,
    }
}

/// `w` on Claude Code, then Enter: trusted and allowed with alike's own
/// server, asked about once.
fn launch_with_workers(alike: &mut Alike) {
    choose_workers(alike, false);
    allow_and_launch(alike);
}

/// `w` on Claude Code, twice for its workers in a tab of their own (`tab`).
fn choose_workers(alike: &mut Alike, tab: bool) {
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("w workers");
    alike.keys("gw");
    alike.wait_for("Claude Code's next session can start agents allowed here");
    alike.wait_for("→ workers");
    if tab {
        alike.keys("w");
        alike.wait_for("in a tab of their own.");
        alike.wait_for("→ workers in a tab");
    }
}

/// Enter on the chosen agent: trusted and allowed, asked about once.
fn allow_and_launch(alike: &mut Alike) {
    alike.keys("\r");
    alike.wait_until("trust asked", |s| {
        s.contains("Trust “proj”?") && s.contains("y trust")
    });
    alike.keys("y");
    let screen = alike.wait_until("the approval", |s| s.contains("y allow"));
    assert!(screen.contains("alike (built in)"), "{screen}");
    alike.keys("y");
}

fn quit(mut trial: Trial) {
    let alike = &mut trial.alike;
    alike.keys(&format!("{CTRL_G}q"));
    alike.wait_until("quit asked", |s| s.contains("y quit"));
    alike.keys("y");
    assert_eq!(alike.wait_for_exit().code, 0);
    assert!(!trial.sockets.path().join("s").exists());
}

#[test]
fn an_agent_launched_with_w_gets_alikes_tools_once_allowed() {
    let mut trial = trial("");
    let (home, alike) = (trial.home.clone(), &mut trial.alike);

    // w on Claude Code: its next session gets alike's own server.
    launch_with_workers(alike);

    // Its tools, through the bridge: Claude Code itself may be started here,
    // the others are not installed.
    let screen = alike.wait_for("FAKE-CLAUDE-DONE");
    assert!(screen.contains("SERVERS:alike"), "{screen}");
    assert!(screen.contains("HELLO:alike"), "{screen}");
    assert!(screen.contains("TOOLS:list_agents"), "{screen}");
    assert!(screen.contains("CAN:claude-code"), "{screen}");
    assert!(screen.contains("CANNOT:"), "{screen}");
    assert!(screen.contains("codex"), "{screen}");
    assert!(screen.contains("CODEX:"), "{screen}");
    assert!(
        fs::read_to_string(home.join(".alike-data/mcp-approvals.json"))
            .unwrap()
            .contains("alike--workers"),
        "the approval is recorded"
    );

    // w twice more, past workers in a tab: the next session gets no such
    // server, and nothing is asked.
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("w workers");
    alike.keys("gww");
    alike.wait_for("Claude Code's next session starts no agents.");
    alike.keys("\r");
    alike.wait_for("SERVERS:none");
    quit(trial);
}

#[test]
fn an_orchestrator_starts_workers_beside_it_each_on_its_task() {
    let mut trial = trial("1");
    let alike = &mut trial.alike;
    launch_with_workers(alike);
    let screen = alike.wait_for("FAKE-CLAUDE-DONE");

    // What can't be given to an agent, or what isn't allowed, is refused.
    assert!(screen.contains("DASH-REFUSED:True"), "{screen}");
    assert!(screen.contains("CODEX-REFUSED:True"), "{screen}");

    // Two workers, each on its own branch, in panes beside the orchestrator,
    // each started on its task.
    assert!(screen.contains("SPAWNED:1:claude-code"), "{screen}");
    assert!(screen.contains("SPAWNED:2"), "{screen}");
    assert!(screen.contains("WORKERS:1=working,2=working"), "{screen}");
    let screen = alike.wait_until("both workers", |s| {
        s.contains("WORKER-TASK:Write parser") && s.contains("WORKER-TASK:Write docs")
    });
    // Workers never get alike's own server: they do not start workers.
    assert!(screen.contains("WORKER-MCP:False"), "{screen}");
    assert!(!screen.contains("WORKER-MCP:True"), "{screen}");
    assert!(screen.contains("1 · claude-code · parser"), "{screen}");
    assert!(screen.contains("2 · claude-code"), "{screen}");
    // One column beside the orchestrator, the second below the first.
    let (orchestrator, _) = alike.find("─ Claude Code ─").unwrap();
    let (first_col, first_row) = alike.find("1 · claude-code · parser").unwrap();
    let (second_col, second_row) = alike.find("2 · claude-code").unwrap();
    assert!(first_col > orchestrator, "{screen}");
    assert_eq!(first_col, second_col, "{screen}");
    assert!(second_row > first_row, "{screen}");
    // The keys stay with the orchestrator: its tab is labelled by its pane.
    assert!(screen.contains("2 Claude Code"), "{screen}");

    // The Agents panel lists them under it, by number, as their panes are
    // titled.
    let (lead_col, lead_row) = alike.find("Claude Code  running · 2 workers").unwrap();
    let (first_col, first_row) = alike.find("1 · Claude Code · parser  running").unwrap();
    let (second_col, second_row) = alike.find("2 · Claude Code  running").unwrap();
    assert_eq!(
        (first_row, second_row),
        (lead_row + 1, lead_row + 2),
        "{screen}"
    );
    assert_eq!(
        (first_col, second_col),
        (lead_col + 2, lead_col + 2),
        "{screen}"
    );
    quit(trial);
}

#[test]
fn an_orchestrator_waits_for_reads_reviews_and_stops_its_worker() {
    let mut trial = trial("watch");
    let alike = &mut trial.alike;
    launch_with_workers(alike);
    let screen = alike.wait_for("FAKE-CLAUDE-DONE");
    // It waited until the worker's screen was still, then read it.
    assert!(screen.contains("SPAWNED:1"), "{screen}");
    assert!(screen.contains("WAITED:False:1=waiting"), "{screen}");
    assert!(screen.contains("READ:True"), "{screen}");
    // What it changed in its worktree, on its branch.
    assert!(screen.contains("CHANGES:True"), "{screen}");
    // Only its own workers.
    assert!(screen.contains("NO-WORKER:True"), "{screen}");
    // Stopped: its agent ends, its session stays.
    assert!(screen.contains("STOPPED:True"), "{screen}");
    assert!(
        screen.contains("AFTER:ended") || screen.contains("AFTER:exited"),
        "{screen}"
    );
    quit(trial);
}

#[test]
fn six_workers_run_at_most_and_those_with_no_room_beside_go_in_a_tab() {
    let mut trial = trial("many");
    let alike = &mut trial.alike;
    launch_with_workers(alike);
    let screen = alike.wait_for("FAKE-CLAUDE-DONE");

    // Six running at a time: the seventh is refused, and told why.
    assert!(screen.contains("STARTED:1,2,3,4,5,6"), "{screen}");
    assert!(screen.contains("LIMIT:True"), "{screen}");

    // Beside the orchestrator while a pane there fits: four in 30 rows.
    let (first_col, first_row) = alike.find("1 · claude-code").unwrap();
    let (fourth_col, fourth_row) = alike.find("4 · claude-code").unwrap();
    assert!(first_row > 0, "{screen}");
    assert_eq!(first_col, fourth_col, "{screen}");
    assert!(fourth_row > first_row, "{screen}");
    // The fifth in a tab of its own, behind: the keys stay where they were.
    assert_eq!(
        alike.find("3 5 · claude-code").map(|(_, row)| row),
        Some(0),
        "{screen}"
    );
    assert!(alike.find("6 · claude-code").is_none(), "{screen}");

    // All six listed under it in the Agents panel. Enter on the sixth opens
    // its tab: it is below the fifth there.
    assert!(
        screen.contains("Claude Code  running · 6 workers"),
        "{screen}"
    );
    assert!(screen.contains("6 · Claude Code  running"), "{screen}");
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("w workers");
    alike.keys("G\r");
    let screen = alike.wait_for("WORKER-TASK:Task 6");
    let (_, fifth_row) = alike.find("─ 5 · claude-code").unwrap();
    let (_, sixth_row) = alike.find("─ 6 · claude-code").unwrap();
    assert!(sixth_row > fifth_row, "{screen}");
    quit(trial);
}

#[test]
fn w_twice_puts_the_workers_in_a_tab_of_their_own_listed_by_name() {
    let mut trial = trial("1");
    let alike = &mut trial.alike;
    choose_workers(alike, true);
    allow_and_launch(alike);
    let screen = alike.wait_for("FAKE-CLAUDE-DONE");
    assert!(screen.contains("SPAWNED:1:claude-code"), "{screen}");
    assert!(screen.contains("SPAWNED:2"), "{screen}");

    // No worker beside the orchestrator: they are in a tab behind it, named
    // by the first, and listed under it in the Agents panel.
    assert!(alike.find("─ 1 · claude-code").is_none(), "{screen}");
    assert!(alike.find("─ 2 · claude-code").is_none(), "{screen}");
    assert_eq!(
        alike.find("3 1 · claude-code · parser").map(|(_, row)| row),
        Some(0),
        "{screen}"
    );
    let (lead_col, lead_row) = alike.find("Claude Code  running · 2 workers").unwrap();
    let (first_col, first_row) = alike.find("1 · Claude Code · parser  running").unwrap();
    assert_eq!(
        (first_col, first_row),
        (lead_col + 2, lead_row + 1),
        "{screen}"
    );

    // Enter on the second shows the tab: the second below the first there.
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("w workers");
    alike.keys("G\r");
    let screen = alike.wait_until("both workers", |s| {
        s.contains("WORKER-TASK:Write parser") && s.contains("WORKER-TASK:Write docs")
    });
    let (_, first_row) = alike.find("─ 1 · claude-code · parser").unwrap();
    let (_, second_row) = alike.find("─ 2 · claude-code").unwrap();
    assert!(second_row > first_row, "{screen}");
    assert!(!screen.contains("FAKE-CLAUDE-DONE"), "{screen}");
    quit(trial);
}

#[test]
fn in_a_plain_folder_workers_start_once_git_is_set_up_there() {
    let mut trial = trial_with("1", false);
    let proj = trial.home.join("proj");
    let alike = &mut trial.alike;

    // The panel offers it, and so does w.
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("no Git here: g sets it up");
    alike.keys("w");
    let screen = alike.wait_until("what it needs", |s| s.contains("once Git is set up here"));
    assert!(screen.contains("→ workers"), "{screen}");

    // Enter asks to trust the folder, then to set Git up; n leaves it alone.
    alike.keys("\r");
    alike.wait_until("trust asked", |s| s.contains("y trust"));
    alike.keys("y");
    let screen = alike.wait_until("Git asked", |s| {
        s.contains("Set Git up in “proj”?") && s.contains("y set up")
    });
    assert!(screen.contains("on this Mac only: nothing is"), "{screen}");
    assert!(screen.contains("no GitHub and no account"), "{screen}");
    alike.keys("n");
    alike.wait_until("no question", |s| !s.contains("y set up"));
    assert!(!proj.join(".git").exists());

    // y sets it up, then goes on to the approval, and the workers start.
    alike.keys("\r");
    alike.wait_until("Git asked again", |s| s.contains("y set up"));
    alike.keys("y");
    let screen = alike.wait_until("the approval", |s| s.contains("y allow"));
    assert!(screen.contains("worktree of its own"), "{screen}");
    alike.keys("y");
    let screen = alike.wait_for("FAKE-CLAUDE-DONE");
    assert!(screen.contains("SPAWNED:1:claude-code"), "{screen}");
    assert!(screen.contains("SPAWNED:2"), "{screen}");

    // One commit, on this machine only, and the folder as it was.
    assert_eq!(git(&proj, &["rev-list", "--count", "HEAD"]).trim(), "1");
    assert_eq!(git(&proj, &["remote"]), "");
    assert_eq!(git(&proj, &["status", "--porcelain"]), "");
    assert_eq!(
        fs::read_to_string(proj.join("README.md")).unwrap(),
        "hello\n"
    );
    quit(trial);
}

#[test]
fn g_sets_git_up_by_itself_and_never_around_the_home_folder() {
    let mut trial = trial_with("", false);
    let home = trial.home.clone();
    let alike = &mut trial.alike;
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("no Git here: g sets it up");
    alike.keys("g");
    alike.wait_until("Git asked", |s| s.contains("y set up"));
    alike.keys("y");
    alike.wait_for("Git is set up in proj, on this Mac only (1 file).");
    alike.wait_for("each session: a worktree");
    assert!(home.join("proj/.git").is_dir());

    // The home folder is refused before anything is asked.
    alike.keys(&format!("{CTRL_G}h"));
    alike.wait_for("/cd");
    alike.keys(&format!("/cd {}\r", home.display()));
    let name = home.file_name().unwrap().to_string_lossy().into_owned();
    alike.wait_for_space(&name);
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("no Git here: g sets it up");
    alike.keys("g");
    let screen = alike.wait_for("your home folder is in it");
    assert!(!screen.contains("y set up"), "{screen}");
    assert!(!home.join(".git").exists());
    // Nothing runs, so nothing is asked.
    alike.keys(&format!("{CTRL_G}q"));
    assert_eq!(alike.wait_for_exit().code, 0);
}

#[test]
fn a_second_agent_in_a_plain_folder_asks_to_set_git_up() {
    let mut trial = trial_with("", false);
    let proj = trial.home.join("proj");
    let alike = &mut trial.alike;

    // The first works directly in the folder: nothing asks for Git.
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("no Git here: g sets it up");
    alike.keys("\r");
    alike.wait_until("trust asked", |s| s.contains("y trust"));
    alike.keys("y");
    let screen = alike.wait_until("the approval", |s| s.contains("y allow"));
    assert!(screen.contains("no Git"), "{screen}");
    alike.keys("y");
    alike.wait_for("SERVERS:none");
    assert!(!proj.join(".git").exists());

    // A second one needs a copy: asked at once, saying why.
    alike.keys(&format!("{CTRL_G}a"));
    alike.wait_for("running · in your");
    alike.keys("\x1b[H\r");
    let screen = alike.wait_until("Git asked", |s| {
        s.contains("Set Git up in “proj”?") && s.contains("y set up")
    });
    assert!(
        screen.contains("An agent is running in this folder"),
        "{screen}"
    );

    // It starts in a worktree, and the first still runs in the folder.
    alike.keys("y");
    alike.wait_until("the second", |s| s.contains("3 Claude Code"));
    alike.keys(&format!("{CTRL_G}a"));
    let screen = alike.wait_until("both running", |s| s.matches("  running").count() == 2);
    assert_eq!(screen.matches("running · in your").count(), 1, "{screen}");
    assert!(screen.contains("each session: a worktree"), "{screen}");
    let copies = git(&proj, &["worktree", "list"]);
    assert_eq!(copies.lines().count(), 2, "{copies}");
    quit(trial);
}
