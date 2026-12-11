//! `alike`'s own MCP server, the one that lets an agent start agents in panes
//! beside it (ADR 0026). The MCP runtime answers it on the session's own socket
//! (`alike_mcp::builtin`), so the session asking is known and no tool takes one.
//! Each call comes to the app's loop, which has the panes and sessions, and its
//! answer goes back to the agent.

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use alike_core::agent::AgentSessionId;
use alike_core::id::IntegrationId;
use alike_core::mcp::WORKERS_SERVER;
use alike_mcp::builtin::{Tool, Tools};
use serde_json::{Value, json};

use crate::app::Msg;

/// What its tools may do, as the approval says: another version asks again.
pub const VERSION: u32 = 1;

/// Most workers one orchestrator has running at a time.
pub const MAX_RUNNING: usize = 6;

/// Most workers one orchestrator starts while `alike` runs.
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
/// build can be given another (`ALIKE_TEST_QUIET_MS`), for tests.
pub fn quiet() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("ALIKE_TEST_QUIET_MS")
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

const INSTRUCTIONS: &str = "alike, the terminal workspace you run in, can start other coding agents \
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

/// Where an orchestrator's workers open, as chosen with `w` (ADR 0028).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Place {
    /// Beside the orchestrator's pane, one below the other.
    #[default]
    Beside,
    /// In a tab of their own behind it, one below the other: the orchestrator
    /// keeps its width, and the Agents panel lists them by name.
    Tab,
}

/// The workers one orchestrator started, in order, and where they open.
#[derive(Default)]
pub struct Crew {
    pub workers: Vec<Worker>,
    pub place: Place,
}

/// What the Agents panel says of a session among an orchestrator's workers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// It started workers, this many of them listed under it.
    Orchestrator(usize),
    /// Worker `number` of an orchestrator, `under` it when that is listed too.
    Worker {
        number: usize,
        label: String,
        under: bool,
    },
}

/// The order the Agents panel lists `sessions` in, as indexes into it: each
/// orchestrator's workers right under it, in the order it started them, and
/// every other session where it was. With the mark of each one in a crew.
pub fn by_crew(
    sessions: &[AgentSessionId],
    crews: &HashMap<AgentSessionId, Crew>,
) -> (Vec<usize>, HashMap<AgentSessionId, Mark>) {
    let at: HashMap<AgentSessionId, usize> = sessions
        .iter()
        .enumerate()
        .map(|(i, &id)| (id, i))
        .collect();
    let lead: HashMap<AgentSessionId, (AgentSessionId, &Worker)> = crews
        .iter()
        .flat_map(|(&lead, crew)| crew.workers.iter().map(move |w| (w.session, (lead, w))))
        .collect();
    let mut order = Vec::with_capacity(sessions.len());
    let mut marks = HashMap::new();
    for (i, id) in sessions.iter().enumerate() {
        match lead.get(id) {
            // Listed under its orchestrator, below.
            Some((by, _)) if at.contains_key(by) => continue,
            Some((_, worker)) => {
                marks.insert(*id, worker_mark(worker, false));
            }
            None => {}
        }
        order.push(i);
        let Some(crew) = crews.get(id) else {
            continue;
        };
        let before = order.len();
        for worker in &crew.workers {
            if let Some(&w) = at.get(&worker.session) {
                order.push(w);
                marks.insert(worker.session, worker_mark(worker, true));
            }
        }
        if order.len() > before {
            marks.insert(*id, Mark::Orchestrator(order.len() - before));
        }
    }
    (order, marks)
}

fn worker_mark(worker: &Worker, under: bool) -> Mark {
    Mark::Worker {
        number: worker.number,
        label: worker.label.clone(),
        under,
    }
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
user allows agents in alike's Agents panel.",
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
done. It starts exactly as the user would start it from alike's Agents panel. Returns its worker \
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
            .map_err(|_| "alike is ending".to_owned())?;
        answer
            .recv_timeout(ANSWER_WAIT)
            .map_err(|_| "alike did not answer in time".to_owned())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker(number: usize, session: u32, label: &str) -> Worker {
        Worker {
            number,
            session: AgentSessionId(session),
            agent: "claude-code".to_owned(),
            label: label.to_owned(),
        }
    }

    fn ids(ids: &[u32]) -> Vec<AgentSessionId> {
        ids.iter().map(|&id| AgentSessionId(id)).collect()
    }

    #[test]
    fn workers_are_listed_under_their_orchestrator_in_the_order_it_started_them() {
        // 1 an ordinary session, 2 an orchestrator, 3 and 4 its workers (the
        // second started first), 5 another ordinary session between them.
        let mut crews = HashMap::new();
        crews.insert(
            AgentSessionId(2),
            Crew {
                workers: vec![worker(1, 4, "parser"), worker(2, 3, "")],
                ..Crew::default()
            },
        );
        let (order, marks) = by_crew(&ids(&[1, 2, 3, 5, 4]), &crews);
        // 1, 2, then 4 and 3 under it, then 5.
        assert_eq!(order, vec![0, 1, 4, 2, 3]);
        assert_eq!(marks.get(&AgentSessionId(1)), None);
        assert_eq!(marks.get(&AgentSessionId(5)), None);
        assert_eq!(marks[&AgentSessionId(2)], Mark::Orchestrator(2));
        assert_eq!(
            marks[&AgentSessionId(4)],
            Mark::Worker {
                number: 1,
                label: "parser".to_owned(),
                under: true
            }
        );
        assert_eq!(
            marks[&AgentSessionId(3)],
            Mark::Worker {
                number: 2,
                label: String::new(),
                under: true
            }
        );
    }

    #[test]
    fn a_removed_session_leaves_the_rest_of_its_crew_listed() {
        let mut crews = HashMap::new();
        crews.insert(
            AgentSessionId(2),
            Crew {
                workers: vec![worker(1, 3, ""), worker(2, 4, "")],
                ..Crew::default()
            },
        );
        // Worker 1 removed: the orchestrator counts the one still listed.
        let (order, marks) = by_crew(&ids(&[2, 4]), &crews);
        assert_eq!(order, vec![0, 1]);
        assert_eq!(marks[&AgentSessionId(2)], Mark::Orchestrator(1));
        // The orchestrator removed: its workers stay where they were, by
        // number, not under anything.
        let (order, marks) = by_crew(&ids(&[3, 1, 4]), &crews);
        assert_eq!(order, vec![0, 1, 2]);
        assert!(!marks.contains_key(&AgentSessionId(2)));
        assert_eq!(
            marks[&AgentSessionId(4)],
            Mark::Worker {
                number: 2,
                label: String::new(),
                under: false
            }
        );
    }
}
