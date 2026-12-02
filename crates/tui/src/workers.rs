//! `x8ai`'s own MCP server, the one that lets an agent start agents in panes
//! beside it (ADR 0026). The MCP runtime answers it on the session's own socket
//! (`x8ai_mcp::builtin`), so the session asking is known and no tool takes one.
//! Each call comes to the app's loop, which has the panes and sessions, and its
//! answer goes back to the agent.

use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use x8ai_core::agent::AgentSessionId;
use x8ai_core::id::IntegrationId;
use x8ai_core::mcp::WORKERS_SERVER;
use x8ai_mcp::builtin::{Tool, Tools};

use crate::app::Msg;

/// What its tools may do, as the approval says: another version asks again.
pub const VERSION: u32 = 1;

/// Most workers one orchestrator has running at a time.
pub const MAX_RUNNING: usize = 6;

/// Most workers one orchestrator starts while `x8ai` runs.
pub const MAX_STARTED: usize = 20;

/// Longest label of a worker's pane, in characters.
pub const MAX_LABEL: usize = 40;

/// A running worker that printed nothing for this long is waiting: done, or
/// asking the user something. While agents work they keep redrawing.
const QUIET: Duration = Duration::from_secs(10);

/// Most seconds `wait_for_agents` waits, under the shortest time an agent
/// waits for a tool (Codex: 60 s).
pub const MAX_WAIT: u64 = 50;

/// Most lines `read_agent` reads.
pub const MAX_LINES: u64 = 200;

/// How much of a worker's diff `agent_changes` gives.
pub const MAX_DIFF: usize = 40 * 1024;

/// How long a running worker may print nothing and still be working. A debug
/// build can be given another (`X8AI_TEST_QUIET_MS`), for tests.
pub fn quiet() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("X8AI_TEST_QUIET_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    QUIET
}

/// How long a tool call waits for the app's loop: starting a worker makes a
/// worktree. Under the shortest time an agent waits for a tool (Codex: 60 s).
const ANSWER_WAIT: Duration = Duration::from_secs(45);

const INSTRUCTIONS: &str = "x8ai, the terminal workspace you run in, can start other coding agents \
for you, each in a pane beside yours that the user watches. list_agents says which agents you may \
start in this folder, and lists the workers you started. spawn_agent starts one on a task, in a \
Git worktree of its own on a new branch. wait_for_agents waits for them to finish, read_agent \
reads a worker's screen, agent_changes shows what it changed, and stop_agent stops it. A worker \
that is waiting has finished or is asking the user something: read its screen to tell, and tell \
the user when it needs them. You cannot type into a worker.";

/// A worker an orchestrator started.
pub struct Worker {
    /// From 1, as its pane is titled.
    pub number: usize,
    pub session: AgentSessionId,
    pub agent: String,
    pub label: String,
}

/// The workers one orchestrator started, in order.
#[derive(Default)]
pub struct Crew {
    pub workers: Vec<Worker>,
}

/// The id a session records it under.
pub fn server_id() -> IntegrationId {
    IntegrationId::new(WORKERS_SERVER).expect("a valid id")
}

/// Whether a session with these MCP servers gets it.
pub fn wanted(mcp: &[IntegrationId]) -> bool {
    mcp.iter().any(|id| id.as_str() == WORKERS_SERVER)
}

/// A tool call, for the app's loop to answer on `reply`.
pub struct Call {
    pub session: AgentSessionId,
    pub tool: String,
    pub arguments: Value,
    pub reply: Sender<Result<String, String>>,
}

/// The tools of one session's agent.
pub struct WorkerTools {
    session: AgentSessionId,
    tx: Sender<Msg>,
}

impl WorkerTools {
    pub fn new(session: AgentSessionId, tx: Sender<Msg>) -> Self {
        Self { session, tx }
    }
}

impl Tools for WorkerTools {
    fn instructions(&self) -> String {
        INSTRUCTIONS.to_owned()
    }

    fn list(&self) -> Vec<Tool> {
        vec![
            Tool {
                name: "list_agents",
                description: "The coding agents you may start in this folder, the reason each \
other agent can't be started, and the workers you started, with their state and branch. The \
user allows agents in x8ai's Agents panel.",
                input_schema: json!({
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false,
                }),
            },
            Tool {
                name: "spawn_agent",
                description: "Starts a coding agent on a task, in a pane beside yours that the \
user watches. It works in a Git worktree of its own, on a new branch based on the commit the \
user has checked out (not on your branch); merge or cherry-pick its branch with git when it is \
done. It starts exactly as the user would start it from x8ai's Agents panel. Returns its worker \
number and branch.",
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "agent": {
                            "type": "string",
                            "description": "Which agent, as list_agents names it: \"claude-code\" or \"codex\".",
                        },
                        "task": {
                            "type": "string",
                            "description": "What it is to do: its first prompt. More than one word, at most 16 KiB.",
                        },
                        "label": {
                            "type": "string",
                            "description": "A few words for its pane's title, at most 40 characters.",
                        },
                    },
                    "required": ["agent", "task"],
                    "additionalProperties": false,
                }),
            },
            Tool {
                name: "wait_for_agents",
                description: "Waits until one of the workers stops working: it is waiting \
(finished, or asking the user something) or has exited. Without workers named, those working \
now. Returns the workers' states, after at most `seconds` (50 at most); call it again to wait \
longer.",
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "workers": {
                            "type": "array",
                            "items": { "type": "integer" },
                            "description": "Worker numbers, as spawn_agent returned them.",
                        },
                        "seconds": {
                            "type": "integer",
                            "description": "How long to wait at most: 30 if left out, 50 at most.",
                        },
                    },
                    "additionalProperties": false,
                }),
            },
            Tool {
                name: "read_agent",
                description: "The last lines of a worker's screen and scrollback, as text.",
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "worker": { "type": "integer" },
                        "lines": {
                            "type": "integer",
                            "description": "How many: 60 if left out, 200 at most.",
                        },
                    },
                    "required": ["worker"],
                    "additionalProperties": false,
                }),
            },
            Tool {
                name: "agent_changes",
                description: "What a worker changed in its worktree: its branch, its commits, \
the files, and the diff since its base (cut at 40 KB, and said so).",
                input_schema: json!({
                    "type": "object",
                    "properties": { "worker": { "type": "integer" } },
                    "required": ["worker"],
                    "additionalProperties": false,
                }),
            },
            Tool {
                name: "stop_agent",
                description: "Stops a worker's agent. Its session, worktree and branch stay; \
only the user removes them.",
                input_schema: json!({
                    "type": "object",
                    "properties": { "worker": { "type": "integer" } },
                    "required": ["worker"],
                    "additionalProperties": false,
                }),
            },
        ]
    }

    fn call(&self, name: &str, arguments: &Value) -> Result<String, String> {
        match name {
            "wait_for_agents" => self.wait(arguments),
            _ => self.ask(name, arguments),
        }
    }
}

impl WorkerTools {
    /// Waits here, asking the app's loop for the workers' states twice a
    /// second, so the loop itself never waits.
    fn wait(&self, arguments: &Value) -> Result<String, String> {
        let seconds = match arguments.get("seconds") {
            None => 30,
            Some(value) => value
                .as_u64()
                .ok_or("seconds: a whole number")?
                .min(MAX_WAIT),
        };
        let named: Option<Vec<u64>> = match arguments.get("workers") {
            None => None,
            Some(value) => Some(
                value
                    .as_array()
                    .and_then(|a| a.iter().map(Value::as_u64).collect())
                    .ok_or("workers: a list of worker numbers")?,
            ),
        };
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut watched: Option<Vec<u64>> = named;
        loop {
            let states: Vec<Value> = serde_json::from_str(&self.ask("worker_states", &json!({}))?)
                .map_err(|e| e.to_string())?;
            let state_of = |n: u64| {
                states
                    .iter()
                    .find(|w| w["worker"].as_u64() == Some(n))
                    .map(|w| w["state"].as_str().unwrap_or_default().to_owned())
            };
            let watching = watched.get_or_insert_with(|| {
                states
                    .iter()
                    .filter(|w| w["state"] == "working")
                    .filter_map(|w| w["worker"].as_u64())
                    .collect()
            });
            if let Some(unknown) = watching.iter().find(|&&n| state_of(n).is_none()) {
                return Err(format!("you have no worker {unknown}"));
            }
            let done = watching.is_empty()
                || watching
                    .iter()
                    .any(|&n| state_of(n).as_deref() != Some("working"));
            if done || Instant::now() >= deadline {
                let answer = json!({ "timedOut": !done, "workers": states });
                return Ok(serde_json::to_string_pretty(&answer).expect("serializable"));
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// One call, answered by the app's loop.
    fn ask(&self, name: &str, arguments: &Value) -> Result<String, String> {
        let (reply, answer) = mpsc::channel();
        self.tx
            .send(Msg::Tool(Call {
                session: self.session,
                tool: name.to_owned(),
                arguments: arguments.clone(),
                reply,
            }))
            .map_err(|_| "x8ai is ending".to_owned())?;
        answer
            .recv_timeout(ANSWER_WAIT)
            .map_err(|_| "x8ai did not answer in time".to_owned())?
    }
}
