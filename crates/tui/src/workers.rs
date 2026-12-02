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

/// How long a tool call waits for the app's loop.
const ANSWER_WAIT: Duration = Duration::from_secs(10);

const INSTRUCTIONS: &str = "x8ai, the terminal workspace you run in, can start other coding agents \
for you, each in a pane beside yours that the user watches. list_agents says which agents you may \
start in this folder, and why the others can't be started.";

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
        vec![Tool {
            name: "list_agents",
            description: "The coding agents you may start in this folder, each in a pane beside \
yours, and the reason each other agent can't be started. The user allows agents in x8ai's \
Agents panel.",
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false,
            }),
        }]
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
