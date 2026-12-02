//! `x8ai`'s own MCP server, the one that lets an agent start agents in panes
//! beside it (ADR 0026). The MCP runtime answers it on the session's own socket
//! (`x8ai_mcp::builtin`), so the session asking is known and no tool takes one.
//! Each call comes to the app's loop, which has the panes and sessions, and its
//! answer goes back to the agent.

use std::sync::mpsc::{self, Sender};
use std::time::Duration;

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

/// How long a tool call waits for the app's loop: starting a worker makes a
/// worktree. Under the shortest time an agent waits for a tool (Codex: 60 s).
const ANSWER_WAIT: Duration = Duration::from_secs(45);

const INSTRUCTIONS: &str = "x8ai, the terminal workspace you run in, can start other coding agents \
for you, each in a pane beside yours that the user watches. list_agents says which agents you may \
start in this folder, and lists the workers you started. spawn_agent starts one on a task, in a \
Git worktree of its own on a new branch.";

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
        ]
    }

    fn call(&self, name: &str, arguments: &Value) -> Result<String, String> {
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
